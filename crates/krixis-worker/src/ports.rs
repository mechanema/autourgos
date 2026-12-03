// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The ports of the run loop in the Worker: the sandbox Container, R2, the clock, AI Gateway over
//! `Fetch`, and the decider. [`FetchHttp`] also carries the calls of the GitHub client:
//! see [`crate::github`].
//!
//! Each one is thin: the loop of `krixis-orchestrator` does the work, and these only move bytes.

use core::cell::RefCell;
use core::time::Duration;

use krixis_agent::gateway::AiGateway;
use krixis_agent::{MessagesRequest, MessagesResponse, ModelClient};
use krixis_core::decision::ProviderRef;
use krixis_core::units::Timestamp;
use krixis_decider::{Context, DecideError, Decider, ModelAnswers, Rubric, TransportError};
use krixis_orchestrator::gateway::{
    GatewayClient, GatewayError, GatewayToken, Http, HttpError, HttpReply,
};
use krixis_orchestrator::github::{GitHubHttp, Method as GitHubMethod};
use krixis_orchestrator::{ArtifactError, ArtifactStore, Clock, Sandbox, SandboxError, Stored};
use krixis_sandbox_client::container::{self, ContainerTransport};
use krixis_sandbox_client::protocol::{
    BaselineResponse, DiffRequest, ExecRequest, JobId, JobStatus, ReadRequest, ReadResponse,
    SecretScanResponse, WriteRequest, WriteResponse,
};
use krixis_sandbox_client::{ClientError, SandboxClient};
use worker::js_sys::Uint8Array;
use worker::{Bucket, Date, Delay, Env, Fetch, Headers, Method, Request, RequestInit, State};

/// The secret binding that holds the AI Gateway token: the only credential of the Worker for
/// model calls. Set it with `wrangler secret put AI_GATEWAY_TOKEN`, or in `.dev.vars` locally.
pub const GATEWAY_TOKEN_SECRET: &str = "AI_GATEWAY_TOKEN";
/// The variable that holds the Cloudflare account id of the gateway.
pub const GATEWAY_ACCOUNT_VAR: &str = "AI_GATEWAY_ACCOUNT_ID";
/// The variable that holds the id of the gateway in the account.
pub const GATEWAY_ID_VAR: &str = "AI_GATEWAY_ID";
/// The R2 binding of the run artifacts.
pub const ARTIFACTS_BINDING: &str = "ARTIFACTS";

/// How long AI Gateway waits for Anthropic, in milliseconds: below the 15 minutes of wall time of
/// an alarm handler.
const MODEL_TIMEOUT_MS: u64 = 10 * 60 * 1_000;
/// How many times the sandbox client asks the agent whether it is up, after a start.
const READY_ATTEMPTS: u32 = 100;
/// The delay between two of these attempts.
const READY_DELAY: Duration = Duration::from_millis(200);

/// The clock of the Worker. Time advances on I/O only, which is enough: the loop reads it at each
/// event.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkerClock;

impl Clock for WorkerClock {
    fn now(&self) -> Timestamp {
        Timestamp(Date::now().as_millis())
    }
}

/// The sandbox Container of the run's Durable Object, started on the first call of a wake with
/// internet access off.
pub struct ContainerSandbox<'a> {
    state: &'a State,
    client: RefCell<Option<SandboxClient<ContainerTransport>>>,
}

impl<'a> ContainerSandbox<'a> {
    /// The sandbox of the Durable Object of `state`.
    pub const fn new(state: &'a State) -> Self {
        Self {
            state,
            client: RefCell::new(None),
        }
    }

    /// The client of the agent: starts the container if it does not run, then waits for the
    /// agent.
    async fn client(&self) -> Result<SandboxClient<ContainerTransport>, SandboxError> {
        if let Some(client) = self.client.borrow().as_ref() {
            return Ok(client.clone());
        }
        let container = self.state.container().ok_or_else(|| {
            SandboxError::Unreachable(
                "no container is configured for the run Durable Object".to_owned(),
            )
        })?;
        container::ensure_started(&container).map_err(sandbox_error)?;
        let client =
            SandboxClient::new(ContainerTransport::connect(&container).map_err(sandbox_error)?);
        client
            .wait_ready(READY_ATTEMPTS, || Delay::from(READY_DELAY))
            .await
            .map_err(sandbox_error)?;
        *self.client.borrow_mut() = Some(client.clone());
        Ok(client)
    }
}

/// The error of the sandbox client, as the loop reads it.
fn sandbox_error(error: ClientError) -> SandboxError {
    match error {
        ClientError::Agent { body, .. } => SandboxError::Agent {
            code: body.code,
            message: body.message,
        },
        other => SandboxError::Unreachable(other.to_string()),
    }
}

impl Sandbox for ContainerSandbox<'_> {
    async fn baseline(&self) -> Result<BaselineResponse, SandboxError> {
        self.client().await?.baseline().await.map_err(sandbox_error)
    }

    async fn exec(&self, request: &ExecRequest) -> Result<JobStatus, SandboxError> {
        self.client()
            .await?
            .exec(request)
            .await
            .map_err(sandbox_error)
    }

    async fn job(&self, job: &JobId, wait_ms: u64) -> Result<JobStatus, SandboxError> {
        self.client()
            .await?
            .job(job, wait_ms)
            .await
            .map_err(sandbox_error)
    }

    async fn read(&self, request: &ReadRequest) -> Result<ReadResponse, SandboxError> {
        self.client()
            .await?
            .read(request)
            .await
            .map_err(sandbox_error)
    }

    async fn write(&self, request: &WriteRequest) -> Result<WriteResponse, SandboxError> {
        self.client()
            .await?
            .write(request)
            .await
            .map_err(sandbox_error)
    }

    async fn diff(&self, request: &DiffRequest) -> Result<Vec<u8>, SandboxError> {
        self.client()
            .await?
            .diff(request)
            .await
            .map_err(sandbox_error)
    }

    async fn secret_scan(&self, patch: &[u8]) -> Result<SecretScanResponse, SandboxError> {
        self.client()
            .await?
            .secret_scan(patch.to_vec())
            .await
            .map_err(sandbox_error)
    }
}

/// The run artifacts in R2. Each key is written once: a key that exists is never overwritten, so
/// that R2 bucket locks stay usable (section 8 of the specification).
pub struct R2Artifacts {
    bucket: Bucket,
}

impl R2Artifacts {
    /// The artifacts in `bucket`.
    pub const fn new(bucket: Bucket) -> Self {
        Self { bucket }
    }
}

impl ArtifactStore for R2Artifacts {
    async fn put(&self, key: &str, body: Vec<u8>) -> Result<Stored, ArtifactError> {
        // Only the run's Durable Object writes under its prefix, one wake at a time: no other
        // writer can create the key between the check and the write.
        let existing = self
            .bucket
            .head(key)
            .await
            .map_err(|error| ArtifactError(format!("cannot check {key}: {error}")))?;
        if existing.is_some() {
            return Ok(Stored::Existing);
        }
        self.bucket
            .put(key, body)
            .execute()
            .await
            .map_err(|error| ArtifactError(format!("cannot write {key}: {error}")))?;
        Ok(Stored::Created)
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, ArtifactError> {
        let object = self
            .bucket
            .get(key)
            .execute()
            .await
            .map_err(|error| ArtifactError(format!("cannot read {key}: {error}")))?;
        let Some(object) = object else {
            return Ok(None);
        };
        let body = object
            .body()
            .ok_or_else(|| ArtifactError(format!("{key} has no body")))?;
        body.bytes()
            .await
            .map(Some)
            .map_err(|error| ArtifactError(format!("cannot read {key}: {error}")))
    }
}

/// One HTTP request with the `Fetch` API of the Worker: the model calls through AI Gateway, and the
/// calls of the GitHub client.
#[derive(Debug, Clone, Copy, Default)]
pub struct FetchHttp;

impl FetchHttp {
    async fn fetch(
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> worker::Result<HttpReply> {
        let request_headers = Headers::new();
        for (name, value) in headers {
            request_headers.set(name, value)?;
        }
        let mut init = RequestInit::new();
        init.with_method(method);
        init.with_headers(request_headers);
        if let Some(body) = body {
            init.with_body(Some(Uint8Array::from(body.as_slice()).into()));
        }
        let request = Request::new_with_init(url, &init)?;
        let mut response = Fetch::Request(request).send().await?;
        Ok(HttpReply {
            status: response.status_code(),
            body: response.bytes().await?,
        })
    }
}

impl Http for FetchHttp {
    async fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<HttpReply, HttpError> {
        // The error of a fetch names no header: the gateway token stays out of it.
        Self::fetch(Method::Post, url, headers, Some(body))
            .await
            .map_err(|error| HttpError(error.to_string()))
    }
}

impl GitHubHttp for FetchHttp {
    async fn send(
        &self,
        method: GitHubMethod,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<HttpReply, HttpError> {
        let method = match method {
            GitHubMethod::Get => Method::Get,
            GitHubMethod::Post => Method::Post,
            GitHubMethod::Patch => Method::Patch,
            GitHubMethod::Delete => Method::Delete,
        };
        // The error of a fetch names no header: the JWT and the installation token stay out of
        // it.
        Self::fetch(method, url, headers, body)
            .await
            .map_err(|error| HttpError(error.to_string()))
    }
}

/// The model of the agents: AI Gateway, or the reason it is not configured.
pub enum ModelPort {
    /// The Anthropic Messages API through AI Gateway.
    Gateway(GatewayClient<FetchHttp>),
    /// The gateway is not configured: every call fails with this reason.
    Missing(String),
}

impl ModelPort {
    /// The model client of `env`: AI Gateway, with the token of its secret binding.
    pub fn from_env(env: &Env) -> Self {
        let var = |name: &str| {
            env.var(name)
                .map(|value| value.to_string())
                .map_err(|_| format!("the variable {name} is not set"))
        };
        let gateway = match (var(GATEWAY_ACCOUNT_VAR), var(GATEWAY_ID_VAR)) {
            (Ok(account_id), Ok(gateway_id)) => AiGateway {
                account_id,
                gateway_id,
            },
            (Err(reason), _) | (_, Err(reason)) => return Self::Missing(reason),
        };
        let Ok(token) = env.secret(GATEWAY_TOKEN_SECRET) else {
            return Self::Missing(format!("the secret {GATEWAY_TOKEN_SECRET} is not set"));
        };
        let token = GatewayToken::new(token.to_string());
        Self::Gateway(GatewayClient::new(
            FetchHttp,
            &gateway,
            &token,
            MODEL_TIMEOUT_MS,
        ))
    }
}

/// A model call that failed.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// The call through AI Gateway failed, error 2044 included.
    #[error(transparent)]
    Gateway(#[from] GatewayError),
    /// AI Gateway is not configured.
    #[error("AI Gateway is not configured: {0}")]
    Missing(String),
}

impl ModelClient for ModelPort {
    type Error = ModelError;

    async fn send(&self, request: &MessagesRequest) -> Result<MessagesResponse, Self::Error> {
        match self {
            Self::Gateway(client) => Ok(client.send(request).await?),
            Self::Missing(reason) => Err(ModelError::Missing(reason.clone())),
        }
    }
}

/// The decider of the Worker until a provider adapter exists (issue #50): every call fails, so the
/// run gets `CommandFailed` and escalates once its retries run out. The mock decider never runs
/// here: it would pass every gate.
#[derive(Debug)]
pub struct NoDecider {
    provider: ProviderRef,
}

impl NoDecider {
    /// The decider that fails every call.
    pub fn new() -> Self {
        Self {
            provider: ProviderRef::new("none", "none", "0"),
        }
    }
}

impl Default for NoDecider {
    fn default() -> Self {
        Self::new()
    }
}

impl Decider for NoDecider {
    fn provider(&self) -> &ProviderRef {
        &self.provider
    }

    async fn decide(
        &self,
        _rubric: &Rubric,
        _context: &Context,
    ) -> Result<ModelAnswers, DecideError> {
        Err(DecideError::Transport(TransportError::new(
            "no Decision Model provider is configured yet (issue #50)",
        )))
    }
}
