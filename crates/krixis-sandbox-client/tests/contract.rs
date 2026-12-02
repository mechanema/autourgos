// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The client against the real agent router, in process: both sides of the protocol agree.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;
use krixis_sandbox_agent::server::{AgentConfig, AppState, router};
use krixis_sandbox_client::protocol::{
    Content, DiffRequest, ErrorCode, ExecRequest, JobEnd, JobId, JobState, ReadRequest,
    WriteRequest,
};
use krixis_sandbox_client::{
    ClientError, HttpRequest, HttpResponse, Method, SandboxClient, Transport, TransportError,
};
use similar_asserts::assert_eq;
use tempfile::TempDir;
use tower::ServiceExt as _;

/// A transport that calls the agent router in process.
struct RouterTransport {
    router: Router,
}

impl Transport for RouterTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = match request.method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Delete => "DELETE",
        };
        let mut builder = Request::builder().method(method).uri(&request.path);
        if request.body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let http_request = builder
            .body(request.body.map_or_else(Body::empty, Body::from))
            .map_err(|err| TransportError(err.to_string()))?;
        // A router never fails: its error type is `Infallible`.
        let Ok(response) = self.router.clone().oneshot(http_request).await;
        let status = response.status().as_u16();
        let body = response
            .into_body()
            .collect()
            .await
            .map_err(|err| TransportError(err.to_string()))?
            .to_bytes()
            .to_vec();
        Ok(HttpResponse { status, body })
    }
}

struct Sandbox {
    workspace: TempDir,
    _state: TempDir,
    client: SandboxClient<RouterTransport>,
}

impl Sandbox {
    fn new() -> Self {
        let workspace = tempfile::tempdir().expect("should create the workspace");
        let state = tempfile::tempdir().expect("should create the state directory");
        let app = AppState::new(AgentConfig {
            workspace: workspace.path().to_path_buf(),
            state_dir: state.path().to_path_buf(),
            ..AgentConfig::default()
        })
        .expect("should build the agent");
        Self {
            workspace,
            _state: state,
            client: SandboxClient::new(RouterTransport {
                router: router(app),
            }),
        }
    }

    fn ws(&self) -> &Path {
        self.workspace.path()
    }
}

fn exec(id: &str, argv: &[&str], wait_ms: u64) -> ExecRequest {
    ExecRequest {
        job_id: JobId::new(id).expect("should accept job id"),
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        timeout_ms: 10_000,
        stdout_limit: None,
        stderr_limit: None,
        wait_ms,
    }
}

#[tokio::test]
async fn health_answers_with_a_stable_boot_id() {
    let sandbox = Sandbox::new();

    let first = sandbox.client.health().await.expect("should answer");
    let second = sandbox.client.health().await.expect("should answer");

    assert_eq!(first.boot_id, second.boot_id);
    assert_eq!(first.version, krixis_sandbox_agent::VERSION);
}

#[tokio::test]
async fn write_then_read_text_and_binary_files() {
    let sandbox = Sandbox::new();
    let binary = vec![0_u8, 159, 146, 150, 255];

    let written = sandbox
        .client
        .write(&WriteRequest {
            path: "src/lib.rs".to_owned(),
            content: Content::text("pub fn f() {}\n"),
        })
        .await
        .expect("should write the text file");
    sandbox
        .client
        .write(&WriteRequest {
            path: "data.bin".to_owned(),
            content: Content::from_bytes(binary.clone()),
        })
        .await
        .expect("should write the binary file");
    let text = sandbox
        .client
        .read(&ReadRequest {
            path: "src/lib.rs".to_owned(),
            max_bytes: None,
        })
        .await
        .expect("should read the text file");
    let data = sandbox
        .client
        .read(&ReadRequest {
            path: "data.bin".to_owned(),
            max_bytes: None,
        })
        .await
        .expect("should read the binary file");

    assert_eq!(written.path, "src/lib.rs");
    assert_eq!(written.bytes_written, 14);
    assert_eq!(text.content, Content::text("pub fn f() {}\n"));
    assert_eq!(data.content.to_bytes().expect("should decode"), binary);
}

#[tokio::test]
async fn refuses_paths_outside_the_workspace() {
    let sandbox = Sandbox::new();
    let outside = tempfile::tempdir().expect("should create a directory");
    fs::write(outside.path().join("secret"), "s").expect("should write");
    symlink(outside.path(), sandbox.ws().join("link")).expect("should create a link");

    let through_link = sandbox
        .client
        .read(&ReadRequest {
            path: "link/secret".to_owned(),
            max_bytes: None,
        })
        .await
        .expect_err("should refuse a link outside");
    let absolute = sandbox
        .client
        .write(&WriteRequest {
            path: outside.path().join("new").display().to_string(),
            content: Content::text("x"),
        })
        .await
        .expect_err("should refuse an absolute path");
    let parent = sandbox
        .client
        .read(&ReadRequest {
            path: "../secret".to_owned(),
            max_bytes: None,
        })
        .await
        .expect_err("should refuse a parent segment");

    assert_eq!(through_link.code(), Some(ErrorCode::OutsideWorkspace));
    assert_eq!(absolute.code(), Some(ErrorCode::InvalidPath));
    assert_eq!(parent.code(), Some(ErrorCode::InvalidPath));
    assert!(
        !outside.path().join("new").exists(),
        "should not write outside"
    );
}

#[tokio::test]
async fn exec_starts_a_job_then_polls_it() {
    let sandbox = Sandbox::new();
    let request = exec("build-1", &["sh", "-c", "sleep 0.2; echo built"], 0);

    let started = sandbox.client.exec(&request).await.expect("should start");
    let again = sandbox
        .client
        .exec(&request)
        .await
        .expect("should return the job");
    let done = sandbox
        .client
        .job(&request.job_id, 10_000)
        .await
        .expect("should poll");

    assert_eq!(started.state, JobState::Running);
    assert_eq!(again.job_id, started.job_id);
    let JobState::Finished { end, stdout, .. } = done.state else {
        panic!("should finish: {done:?}");
    };
    assert_eq!(end, JobEnd::Exited { code: 0 });
    assert_eq!(stdout.content, Content::text("built\n"));
}

#[tokio::test]
async fn deleted_and_unknown_jobs_are_not_found() {
    let sandbox = Sandbox::new();
    let request = exec("long", &["sleep", "30"], 0);
    sandbox.client.exec(&request).await.expect("should start");

    let deleted = sandbox
        .client
        .delete_job(&request.job_id)
        .await
        .expect("should delete");
    let after = sandbox.client.job(&request.job_id, 0).await;

    let JobState::Finished { end, .. } = deleted.state else {
        panic!("should be killed: {deleted:?}");
    };
    assert_eq!(end, JobEnd::Killed);
    assert!(
        after.as_ref().is_err_and(ClientError::is_job_not_found),
        "got {after:?}"
    );
}

#[tokio::test]
async fn diff_returns_the_patch_since_the_baseline() {
    let sandbox = Sandbox::new();
    fs::write(sandbox.ws().join("README.md"), "# Old\n").expect("should write");

    let no_baseline = sandbox
        .client
        .diff(&DiffRequest::default())
        .await
        .expect_err("should need a baseline");
    sandbox.client.baseline().await.expect("should record");
    sandbox
        .client
        .write(&WriteRequest {
            path: "README.md".to_owned(),
            content: Content::text("# New\n"),
        })
        .await
        .expect("should write");
    let patch = sandbox
        .client
        .diff(&DiffRequest::default())
        .await
        .expect("should diff");

    assert_eq!(no_baseline.code(), Some(ErrorCode::NoBaseline));
    let patch = String::from_utf8(patch).expect("should be text");
    assert!(
        patch.contains("diff --git a/README.md b/README.md"),
        "{patch}"
    );
    assert!(patch.contains("-# Old\n+# New\n"), "{patch}");
}
