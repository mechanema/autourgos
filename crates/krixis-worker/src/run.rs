// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The run Durable Object, one per `run_id`, and the sandbox Container it owns.
//!
//! This holds only what the sandbox needs: [`RunObject::sandbox`] starts the container with
//! internet access off and waits for the agent. The state machine of the run lives in
//! `krixis-core` ([ADR-0001]).
//!
//! For local development, `POST /sandbox/smoke` runs fixed probes against the sandbox. It takes
//! no input: no argv, no path. `src/lib.rs` routes to it only when `KRIXIS_DEV_ROUTES` is
//! `enabled`.
//!
//! [ADR-0001]: https://github.com/mechanema/krixis/blob/main/docs/adr/0001-orchestrator-durable-object.md

use core::time::Duration;

use krixis_sandbox_client::container::{self, AGENT_BINARY, ContainerTransport};
use krixis_sandbox_client::protocol::{
    Content, DiffRequest, ExecRequest, JobEnd, JobId, JobState, JobStatus, ReadRequest,
    WriteRequest,
};
use krixis_sandbox_client::{ClientError, SandboxClient};
use serde::Serialize;
use worker::{
    Date, Delay, DurableObject, Env, Method, Request, Response, Result, State, durable_object,
};

/// The path of the smoke probes on the Durable Object.
pub const SMOKE_PATH: &str = "/sandbox/smoke";

/// How many times the Durable Object asks the agent whether it is up, after a start.
const READY_ATTEMPTS: u32 = 100;
/// The delay between two of these attempts.
const READY_DELAY: Duration = Duration::from_millis(200);
/// How long one request waits for a job to end.
const JOB_WAIT_MS: u64 = 10_000;
/// How many waits the smoke probes give a job.
const JOB_POLLS: u32 = 6;
/// A public address: a TCP connection to it opens only with internet access.
const EGRESS_PROBE_ADDRESS: &str = "1.1.1.1:443";
/// The file that the smoke probes write and read back.
const SMOKE_FILE: &str = "smoke/hello.txt";

/// The run Durable Object.
#[durable_object]
pub struct RunObject {
    state: State,
}

impl DurableObject for RunObject {
    fn new(state: State, _env: Env) -> Self {
        Self { state }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if req.method() != Method::Post || req.path() != SMOKE_PATH {
            return Response::error("Not Found", 404);
        }
        match self.smoke().await {
            Ok(report) => Response::from_json(&report),
            Err(err) => Response::error(format!("sandbox smoke check failed: {err}"), 502),
        }
    }
}

impl RunObject {
    /// The client of the sandbox agent: starts the container with internet access off if it
    /// does not run, then waits for the agent.
    async fn sandbox(&self) -> core::result::Result<Sandbox, ClientError> {
        let container = self.state.container().ok_or_else(|| {
            ClientError::Container(
                "no container is configured for the run Durable Object".to_owned(),
            )
        })?;
        let started = container::ensure_started(&container)?;
        let client = SandboxClient::new(ContainerTransport::connect(&container)?);
        let health = client
            .wait_ready(READY_ATTEMPTS, || Delay::from(READY_DELAY))
            .await?;
        Ok(Sandbox {
            client,
            started,
            boot_id: health.boot_id,
        })
    }

    /// Fixed probes: file write and read, a command, the egress check and the patch.
    async fn smoke(&self) -> core::result::Result<SmokeReport, ClientError> {
        let sandbox = self.sandbox().await?;
        let client = &sandbox.client;
        let baseline = client.baseline().await?;
        let content = Content::text("written by the run Durable Object\n");
        let written = client
            .write(&WriteRequest {
                path: SMOKE_FILE.to_owned(),
                content: content.clone(),
            })
            .await?;
        let read = client
            .read(&ReadRequest {
                path: SMOKE_FILE.to_owned(),
                max_bytes: None,
            })
            .await?;
        // A new id per call: the same id would return the job of the previous call.
        let suffix = Date::now().as_millis();
        let command = run_job(
            client,
            job_id("smoke-command", suffix)?,
            &["sh", "-c", "id -un; pwd; ls -A"],
        )
        .await?;
        let egress = run_job(
            client,
            job_id("smoke-egress", suffix)?,
            &[
                AGENT_BINARY,
                "probe-tcp",
                EGRESS_PROBE_ADDRESS,
                "--timeout-ms",
                "3000",
            ],
        )
        .await?;
        let patch = client.diff(&DiffRequest::default()).await?;
        Ok(SmokeReport {
            container_started_now: sandbox.started,
            boot_id: sandbox.boot_id,
            baseline_tree: baseline.tree,
            written_path: written.path,
            read_back_matches: read.content == content,
            command,
            egress_blocked: egress_blocked(&egress),
            egress_probe: egress,
            patch: String::from_utf8_lossy(&patch).into_owned(),
        })
    }
}

/// A client of a ready agent.
struct Sandbox {
    client: SandboxClient<ContainerTransport>,
    started: bool,
    boot_id: String,
}

/// What the smoke probes found.
#[derive(Debug, Serialize)]
struct SmokeReport {
    container_started_now: bool,
    boot_id: String,
    baseline_tree: String,
    written_path: String,
    read_back_matches: bool,
    command: JobStatus,
    /// Whether the TCP probe to a public address failed, as it must with internet access off.
    egress_blocked: bool,
    egress_probe: JobStatus,
    patch: String,
}

fn job_id(prefix: &str, suffix: u64) -> core::result::Result<JobId, ClientError> {
    JobId::new(format!("{prefix}-{suffix}")).map_err(|err| ClientError::Container(err.to_string()))
}

/// Starts a job, then polls it until it ends. The run's state machine polls across alarms
/// instead: the smoke probes are short.
async fn run_job(
    client: &SandboxClient<ContainerTransport>,
    job_id: JobId,
    argv: &[&str],
) -> core::result::Result<JobStatus, ClientError> {
    let request = ExecRequest {
        job_id,
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        timeout_ms: 30_000,
        stdout_limit: None,
        stderr_limit: None,
        wait_ms: JOB_WAIT_MS,
    };
    let mut status = client.exec(&request).await?;
    for _ in 0..JOB_POLLS {
        if status.is_finished() {
            break;
        }
        status = client.job(&request.job_id, JOB_WAIT_MS).await?;
    }
    Ok(status)
}

/// Whether the egress probe ended without a connection.
fn egress_blocked(probe: &JobStatus) -> bool {
    matches!(
        &probe.state,
        JobState::Finished {
            end: JobEnd::Exited { code },
            ..
        } if *code != 0
    )
}
