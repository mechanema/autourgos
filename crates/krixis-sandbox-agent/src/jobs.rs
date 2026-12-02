// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Commands that run as jobs.
//!
//! A job runs in a process group of its own, with an empty environment except the variables of
//! [`INHERITED_ENV`], and no standard input. The agent keeps the first bytes of its output, up to
//! a limit, and keeps reading the pipes so that the command never blocks on a full pipe.
//!
//! When the job exits, runs past its timeout or is deleted, the agent kills its whole process
//! group: background processes that the command started end with it. A process that leaves the
//! group, with `setsid`, escapes this cleanup, but not the end of the container.

use core::time::Duration;
use std::collections::HashMap;
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncRead, AsyncReadExt as _};
use tokio::process::Command;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::protocol::{Content, ExecRequest, JobEnd, JobId, JobState, JobStatus, Output};

/// The variables of the agent environment that a job inherits. Every other variable is dropped.
pub const INHERITED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TZ",
    "CARGO_HOME",
    "RUSTUP_HOME",
];

/// How long the agent waits for the output pipes to close after the process group was killed.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// How long a `DELETE` waits for the killed job to end.
const KILL_GRACE: Duration = Duration::from_secs(5);

/// The limits of the jobs of one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLimits {
    /// How many jobs may run at once.
    pub max_running: usize,
    /// How many jobs the agent keeps, running or finished. The oldest finished jobs go first.
    pub max_retained: usize,
    /// The longest timeout a job may ask for.
    pub max_timeout: Duration,
    /// The output limit of a stream when the request sets none.
    pub default_output_limit: u64,
    /// The largest output limit a request may set.
    pub max_output_limit: u64,
    /// The longest a request may wait for a job to end.
    pub max_wait: Duration,
}

impl Default for JobLimits {
    fn default() -> Self {
        Self {
            max_running: 4,
            max_retained: 64,
            max_timeout: Duration::from_secs(2 * 60 * 60),
            default_output_limit: 64 * 1024,
            max_output_limit: 4 * 1024 * 1024,
            max_wait: Duration::from_secs(60),
        }
    }
}

/// Why a job could not start, or could not be found.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    /// A field of the request is out of range.
    #[error("invalid exec request: {0}")]
    InvalidRequest(String),
    /// No job has this id.
    #[error("no job with id {0}")]
    NotFound(JobId),
    /// A job with this id exists, with a different request.
    #[error("job {0} already exists with a different request")]
    Conflict(JobId),
    /// The limits of running or retained jobs are reached.
    #[error("too many jobs: {0}")]
    TooMany(String),
    /// The program could not start.
    #[error("cannot start {program:?}: {source}")]
    Spawn {
        /// The program of the argv.
        program: String,
        /// The error.
        #[source]
        source: std::io::Error,
    },
}

/// A command to run, already checked: what makes two requests the same job.
#[derive(Debug, Clone, PartialEq, Eq)]
struct JobSpec {
    argv: Vec<String>,
    cwd: PathBuf,
    timeout: Duration,
    stdout_limit: u64,
    stderr_limit: u64,
}

/// The end of a job, and its output.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Finished {
    end: JobEnd,
    stdout: Output,
    stderr: Output,
    elapsed: Duration,
}

/// A job the agent keeps.
#[derive(Debug)]
struct Entry {
    seq: u64,
    spec: JobSpec,
    started: Instant,
    phase: watch::Receiver<Option<Arc<Finished>>>,
    kill: Option<oneshot::Sender<()>>,
}

impl Entry {
    fn is_running(&self) -> bool {
        self.phase.borrow().is_none()
    }
}

#[derive(Debug, Default)]
struct Registry {
    jobs: HashMap<JobId, Entry>,
    next_seq: u64,
}

/// The jobs of one agent.
#[derive(Debug, Clone)]
pub struct Jobs {
    registry: Arc<Mutex<Registry>>,
    limits: JobLimits,
    boot_id: Arc<str>,
}

impl Jobs {
    /// An empty set of jobs.
    pub fn new(limits: JobLimits, boot_id: Arc<str>) -> Self {
        Self {
            registry: Arc::default(),
            limits,
            boot_id,
        }
    }

    /// The limits of these jobs.
    pub fn limits(&self) -> &JobLimits {
        &self.limits
    }

    /// Starts a job in `cwd`, or returns the job that already has this id, then waits up to
    /// `wait_ms` for it to end.
    ///
    /// # Errors
    ///
    /// Returns [`JobError::InvalidRequest`] for an empty argv or a field out of range,
    /// [`JobError::Conflict`] when the id names a different job, [`JobError::TooMany`] at the
    /// job limits, and [`JobError::Spawn`] when the program cannot start.
    pub async fn start(&self, request: &ExecRequest, cwd: PathBuf) -> Result<JobStatus, JobError> {
        let spec = self.check(request, cwd)?;
        self.start_spec(&request.job_id, spec)?;
        self.status(&request.job_id, request.wait_ms).await
    }

    /// The status of a job, after waiting up to `wait_ms` for it to end.
    ///
    /// # Errors
    ///
    /// Returns [`JobError::NotFound`] when no job has this id.
    pub async fn status(&self, job_id: &JobId, wait_ms: u64) -> Result<JobStatus, JobError> {
        let (started, mut phase) = {
            let registry = self.lock();
            let entry = registry
                .jobs
                .get(job_id)
                .ok_or_else(|| JobError::NotFound(job_id.clone()))?;
            (entry.started, entry.phase.clone())
        };
        let wait = Duration::from_millis(wait_ms).min(self.limits.max_wait);
        if !wait.is_zero() && phase.borrow().is_none() {
            // A closed channel means the job task is gone: report what it left.
            let _ended = tokio::time::timeout(wait, phase.wait_for(Option::is_some)).await;
        }
        let finished = phase.borrow().clone();
        Ok(self.to_status(job_id, started, finished.as_deref()))
    }

    /// Kills a job if it runs, waits for it to end, then forgets it.
    ///
    /// # Errors
    ///
    /// Returns [`JobError::NotFound`] when no job has this id.
    pub async fn delete(&self, job_id: &JobId) -> Result<JobStatus, JobError> {
        let mut phase = {
            let mut registry = self.lock();
            let entry = registry
                .jobs
                .get_mut(job_id)
                .ok_or_else(|| JobError::NotFound(job_id.clone()))?;
            if let Some(kill) = entry.kill.take() {
                // The job may have ended already: then nobody listens, and that is fine.
                let _sent = kill.send(());
            }
            entry.phase.clone()
        };
        // The guard of the watch channel must go before `phase` is read again.
        drop(tokio::time::timeout(KILL_GRACE, phase.wait_for(Option::is_some)).await);
        let entry = self
            .lock()
            .jobs
            .remove(job_id)
            .ok_or_else(|| JobError::NotFound(job_id.clone()))?;
        let finished = phase.borrow().clone();
        Ok(self.to_status(job_id, entry.started, finished.as_deref()))
    }

    fn check(&self, request: &ExecRequest, cwd: PathBuf) -> Result<JobSpec, JobError> {
        let invalid = |message: &str| JobError::InvalidRequest(message.to_owned());
        if request.argv.first().is_none_or(String::is_empty) {
            return Err(invalid("argv must name a program"));
        }
        if request.argv.iter().any(|arg| arg.contains('\0')) {
            return Err(invalid("argv must not hold a NUL byte"));
        }
        let timeout = Duration::from_millis(request.timeout_ms);
        if timeout.is_zero() || timeout > self.limits.max_timeout {
            return Err(JobError::InvalidRequest(format!(
                "timeout_ms must be between 1 and {}",
                self.limits.max_timeout.as_millis()
            )));
        }
        let limit = |requested: Option<u64>| {
            let limit = requested.unwrap_or(self.limits.default_output_limit);
            if limit > self.limits.max_output_limit {
                return Err(JobError::InvalidRequest(format!(
                    "output limits must be at most {} bytes",
                    self.limits.max_output_limit
                )));
            }
            Ok(limit)
        };
        Ok(JobSpec {
            argv: request.argv.clone(),
            cwd,
            timeout,
            stdout_limit: limit(request.stdout_limit)?,
            stderr_limit: limit(request.stderr_limit)?,
        })
    }

    /// Spawns the job, unless a job with this id exists. The registry stays locked from the
    /// lookup to the insertion, so two requests with one id start one process.
    fn start_spec(&self, job_id: &JobId, spec: JobSpec) -> Result<(), JobError> {
        let mut registry = self.lock();
        if let Some(entry) = registry.jobs.get(job_id) {
            return if entry.spec == spec {
                Ok(())
            } else {
                Err(JobError::Conflict(job_id.clone()))
            };
        }
        let running = registry.jobs.values().filter(|e| e.is_running()).count();
        if running >= self.limits.max_running {
            return Err(JobError::TooMany(format!(
                "{running} jobs run, the limit is {}",
                self.limits.max_running
            )));
        }
        evict_finished(&mut registry, self.limits.max_retained);
        if registry.jobs.len() >= self.limits.max_retained {
            return Err(JobError::TooMany(format!(
                "{} jobs are kept, the limit is {}",
                registry.jobs.len(),
                self.limits.max_retained
            )));
        }

        let (program, args) = spec
            .argv
            .split_first()
            .ok_or_else(|| JobError::InvalidRequest("argv must name a program".to_owned()))?;
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&spec.cwd)
            .env_clear()
            .envs(
                INHERITED_ENV
                    .iter()
                    .filter_map(|name| std::env::var_os(name).map(|value| (*name, value))),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|source| JobError::Spawn {
            program: program.clone(),
            source,
        })?;
        let started = Instant::now();
        // With `process_group(0)`, the group id is the pid of the child.
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            kill_group(group);
            return Err(JobError::Spawn {
                program: program.clone(),
                source: std::io::Error::other("the output pipes are missing"),
            });
        };
        let (phase_tx, phase_rx) = watch::channel(None);
        let (kill_tx, kill_rx) = oneshot::channel();
        let seq = registry.next_seq;
        registry.next_seq += 1;
        registry.jobs.insert(
            job_id.clone(),
            Entry {
                seq,
                spec: spec.clone(),
                started,
                phase: phase_rx,
                kill: Some(kill_tx),
            },
        );
        tracing::info!(%job_id, ?program, "job started");
        let supervisor = Supervisor {
            job_id: job_id.clone(),
            group,
            timeout: spec.timeout,
            started,
            stdout: Capture::spawn(stdout, spec.stdout_limit),
            stderr: Capture::spawn(stderr, spec.stderr_limit),
        };
        tokio::spawn(supervisor.run(child, kill_rx, phase_tx));
        Ok(())
    }

    fn to_status(
        &self,
        job_id: &JobId,
        started: Instant,
        finished: Option<&Finished>,
    ) -> JobStatus {
        let (elapsed, state) = match finished {
            None => (started.elapsed(), JobState::Running),
            Some(finished) => (
                finished.elapsed,
                JobState::Finished {
                    end: finished.end.clone(),
                    stdout: finished.stdout.clone(),
                    stderr: finished.stderr.clone(),
                },
            ),
        };
        JobStatus {
            job_id: job_id.clone(),
            boot_id: self.boot_id.to_string(),
            elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            state,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        // A panic while the lock was held leaves the map consistent: each update is one insert or
        // one remove.
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Forgets the oldest finished jobs until there is room for one more.
fn evict_finished(registry: &mut Registry, max_retained: usize) {
    while registry.jobs.len() >= max_retained {
        let oldest = registry
            .jobs
            .iter()
            .filter(|(_, entry)| !entry.is_running())
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => {
                registry.jobs.remove(&id);
            }
            None => return,
        }
    }
}

/// Sends SIGKILL to a process group. A group that is already gone is not an error.
fn kill_group(group: Option<Pid>) {
    let Some(group) = group else {
        return;
    };
    match kill_process_group(group, Signal::KILL) {
        Ok(()) | Err(rustix::io::Errno::SRCH) => {}
        Err(err) => tracing::warn!(?group, %err, "cannot kill the process group"),
    }
}

/// Watches one running job until it ends.
struct Supervisor {
    job_id: JobId,
    group: Option<Pid>,
    timeout: Duration,
    started: Instant,
    stdout: Capture,
    stderr: Capture,
}

impl Supervisor {
    async fn run(
        self,
        mut child: tokio::process::Child,
        kill: oneshot::Receiver<()>,
        phase: watch::Sender<Option<Arc<Finished>>>,
    ) {
        let end = tokio::select! {
            status = child.wait() => match status {
                Ok(status) => end_of(status),
                Err(err) => JobEnd::Failed { message: format!("cannot wait for the process: {err}") },
            },
            () = tokio::time::sleep(self.timeout) => {
                kill_group(self.group);
                let _status = child.wait().await;
                JobEnd::TimedOut
            }
            // A dropped sender also kills: the job was forgotten.
            _ = kill => {
                kill_group(self.group);
                let _status = child.wait().await;
                JobEnd::Killed
            }
        };
        let elapsed = self.started.elapsed();
        // The processes that the command left in its group end with it.
        kill_group(self.group);
        let finished = Finished {
            end,
            stdout: self.stdout.finish().await,
            stderr: self.stderr.finish().await,
            elapsed,
        };
        tracing::info!(job_id = %self.job_id, end = ?finished.end, "job finished");
        phase.send_replace(Some(Arc::new(finished)));
    }
}

/// The exit code or the signal of a process.
fn end_of(status: ExitStatus) -> JobEnd {
    match (status.code(), status.signal()) {
        (Some(code), _) => JobEnd::Exited { code },
        (None, Some(signal)) => JobEnd::Signaled { signal },
        (None, None) => JobEnd::Failed {
            message: format!("unknown exit status {status}"),
        },
    }
}

/// The first bytes of one output stream, and how many bytes it had.
#[derive(Debug)]
struct Buffer {
    kept: Vec<u8>,
    limit: usize,
    total: u64,
}

impl Buffer {
    fn push(&mut self, chunk: &[u8]) {
        self.total = self
            .total
            .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        let room = self.limit.saturating_sub(self.kept.len());
        self.kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
    }

    fn to_output(&self) -> Output {
        let truncated = self.total > u64::try_from(self.kept.len()).unwrap_or(u64::MAX);
        let mut kept = self.kept.clone();
        // The limit can cut a UTF-8 character: drop its first bytes so the text stays text.
        if truncated {
            let incomplete_tail = core::str::from_utf8(&kept)
                .err()
                .filter(|err| err.error_len().is_none())
                .map(|err| err.valid_up_to());
            if let Some(valid) = incomplete_tail {
                kept.truncate(valid);
            }
        }
        Output {
            content: Content::from_bytes(kept),
            truncated,
            total_bytes: self.total,
        }
    }
}

/// A task that reads one output stream to its end.
struct Capture {
    buffer: Arc<Mutex<Buffer>>,
    reader: JoinHandle<()>,
}

impl Capture {
    fn spawn(stream: impl AsyncRead + Unpin + Send + 'static, limit: u64) -> Self {
        let buffer = Arc::new(Mutex::new(Buffer {
            kept: Vec::new(),
            limit: usize::try_from(limit).unwrap_or(usize::MAX),
            total: 0,
        }));
        let reader = tokio::spawn(drain(stream, Arc::clone(&buffer)));
        Self { buffer, reader }
    }

    /// Waits a little for the stream to close, then returns what it holds.
    async fn finish(self) -> Output {
        let abort = self.reader.abort_handle();
        if tokio::time::timeout(DRAIN_GRACE, self.reader)
            .await
            .is_err()
        {
            // A process that left the group still holds the pipe: stop reading it.
            abort.abort();
        }
        let buffer = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
        buffer.to_output()
    }
}

/// Reads a stream to its end, and keeps reading past the limit so the writer never blocks.
async fn drain(mut stream: impl AsyncRead + Unpin, buffer: Arc<Mutex<Buffer>>) {
    let mut chunk = vec![0_u8; 8192];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => buffer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(&chunk[..read]),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::path::Path;
    use std::sync::Arc;

    use similar_asserts::assert_eq;

    use super::{Buffer, JobError, JobLimits, Jobs};
    use crate::protocol::{Content, ExecRequest, JobEnd, JobId, JobState, JobStatus};

    fn jobs(limits: JobLimits) -> Jobs {
        Jobs::new(limits, Arc::from("boot-test"))
    }

    fn request(id: &str, argv: &[&str]) -> ExecRequest {
        ExecRequest {
            job_id: JobId::new(id).expect("should accept job id"),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: None,
            timeout_ms: 10_000,
            stdout_limit: None,
            stderr_limit: None,
            wait_ms: 10_000,
        }
    }

    fn finished(status: &JobStatus) -> (&JobEnd, &Content, &Content) {
        match &status.state {
            JobState::Finished {
                end,
                stdout,
                stderr,
            } => (end, &stdout.content, &stderr.content),
            JobState::Running => panic!("job should have finished: {status:?}"),
        }
    }

    #[tokio::test]
    async fn runs_a_command_in_its_working_directory() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());

        let status = jobs
            .start(
                &request("pwd", &["sh", "-c", "pwd; echo err >&2; exit 3"]),
                dir.path().to_path_buf(),
            )
            .await
            .expect("should start the job");

        let (end, stdout, stderr) = finished(&status);
        let cwd = std::fs::canonicalize(dir.path()).expect("should canonicalize");
        assert_eq!(end, &JobEnd::Exited { code: 3 });
        let Content::Utf8(stdout) = stdout else {
            panic!("stdout should be text: {stdout:?}");
        };
        assert_eq!(
            std::fs::canonicalize(Path::new(stdout.trim_end())).expect("should canonicalize"),
            cwd
        );
        assert_eq!(stderr, &Content::text("err\n"));
        assert_eq!(status.boot_id, "boot-test");
    }

    #[tokio::test]
    async fn clears_the_environment() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());

        let status = jobs
            .start(
                &request("env", &["sh", "-c", "env | cut -d= -f1 | sort"]),
                dir.path().to_path_buf(),
            )
            .await
            .expect("should start the job");

        let (_, stdout, _) = finished(&status);
        let Content::Utf8(names) = stdout else {
            panic!("stdout should be text: {stdout:?}");
        };
        for name in names.lines() {
            assert!(
                super::INHERITED_ENV.contains(&name)
                    || ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
                "should not inherit {name}"
            );
        }
    }

    #[tokio::test]
    async fn truncates_output_and_keeps_draining_the_pipe() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());
        let mut exec = request(
            "big",
            &["sh", "-c", "head -c 1000000 /dev/zero | tr '\\0' a"],
        );
        exec.stdout_limit = Some(10);

        let status = jobs
            .start(&exec, dir.path().to_path_buf())
            .await
            .expect("should start the job");

        let JobState::Finished { end, stdout, .. } = &status.state else {
            panic!("job should finish without blocking on a full pipe: {status:?}");
        };
        assert_eq!(end, &JobEnd::Exited { code: 0 });
        assert_eq!(stdout.content, Content::text("aaaaaaaaaa"));
        assert!(stdout.truncated, "should flag the truncation");
        assert_eq!(stdout.total_bytes, 1_000_000);
    }

    #[tokio::test]
    async fn kills_the_process_group_on_timeout() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let marker = dir.path().join("survived");
        let jobs = jobs(JobLimits::default());
        let script = format!("(sleep 1; touch {}) & sleep 30", marker.display());
        let mut exec = request("slow", &["sh", "-c", &script]);
        exec.timeout_ms = 200;

        let status = jobs
            .start(&exec, dir.path().to_path_buf())
            .await
            .expect("should start the job");

        let (end, _, _) = finished(&status);
        assert_eq!(end, &JobEnd::TimedOut);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(!marker.exists(), "should kill the background process too");
    }

    #[tokio::test]
    async fn status_polls_a_running_job_until_it_ends() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());
        let mut exec = request("poll", &["sh", "-c", "sleep 0.3; echo done"]);
        exec.wait_ms = 0;

        let started = jobs
            .start(&exec, dir.path().to_path_buf())
            .await
            .expect("should start the job");
        let done = jobs
            .status(&exec.job_id, 10_000)
            .await
            .expect("should find the job");

        assert_eq!(started.state, JobState::Running);
        let (end, stdout, _) = finished(&done);
        assert_eq!(end, &JobEnd::Exited { code: 0 });
        assert_eq!(stdout, &Content::text("done\n"));
    }

    #[tokio::test]
    async fn the_same_request_starts_one_job() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let counter = dir.path().join("count");
        let jobs = jobs(JobLimits::default());
        let script = format!("echo x >> {}", counter.display());
        let exec = request("once", &["sh", "-c", &script]);

        jobs.start(&exec, dir.path().to_path_buf())
            .await
            .expect("should start the job");
        jobs.start(&exec, dir.path().to_path_buf())
            .await
            .expect("should return the same job");

        assert_eq!(
            std::fs::read_to_string(&counter).expect("should read the counter"),
            "x\n"
        );
    }

    #[tokio::test]
    async fn the_same_id_with_another_request_conflicts() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());

        jobs.start(&request("id", &["true"]), dir.path().to_path_buf())
            .await
            .expect("should start the job");
        let result = jobs
            .start(&request("id", &["false"]), dir.path().to_path_buf())
            .await;

        assert!(
            matches!(result, Err(JobError::Conflict(_))),
            "got {result:?}"
        );
    }

    #[tokio::test]
    async fn delete_kills_and_forgets_a_job() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());
        let mut exec = request("long", &["sleep", "30"]);
        exec.wait_ms = 0;
        jobs.start(&exec, dir.path().to_path_buf())
            .await
            .expect("should start the job");

        let deleted = jobs
            .delete(&exec.job_id)
            .await
            .expect("should delete the job");
        let after = jobs.status(&exec.job_id, 0).await;

        let (end, _, _) = finished(&deleted);
        assert_eq!(end, &JobEnd::Killed);
        assert!(matches!(after, Err(JobError::NotFound(_))), "got {after:?}");
    }

    #[tokio::test]
    async fn refuses_bad_requests() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());
        let mut no_timeout = request("t", &["true"]);
        no_timeout.timeout_ms = 0;
        let mut huge_limit = request("l", &["true"]);
        huge_limit.stdout_limit = Some(u64::MAX);

        for exec in [
            request("e", &[]),
            request("n", &["a\0b"]),
            no_timeout,
            huge_limit,
        ] {
            let result = jobs.start(&exec, dir.path().to_path_buf()).await;
            assert!(
                matches!(result, Err(JobError::InvalidRequest(_))),
                "should refuse {exec:?}, got {result:?}"
            );
        }
    }

    #[tokio::test]
    async fn reports_a_program_that_cannot_start() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits::default());

        let result = jobs
            .start(
                &request("missing", &["krixis-no-such-program"]),
                dir.path().to_path_buf(),
            )
            .await;

        assert!(
            matches!(result, Err(JobError::Spawn { .. })),
            "got {result:?}"
        );
    }

    #[tokio::test]
    async fn limits_running_jobs_and_evicts_finished_ones() {
        let dir = tempfile::tempdir().expect("should create a directory");
        let jobs = jobs(JobLimits {
            max_running: 1,
            max_retained: 2,
            ..JobLimits::default()
        });
        jobs.start(&request("a", &["true"]), dir.path().to_path_buf())
            .await
            .expect("should start a");
        jobs.start(&request("b", &["true"]), dir.path().to_path_buf())
            .await
            .expect("should start b");
        let mut long = request("c", &["sleep", "30"]);
        long.wait_ms = 0;

        jobs.start(&long, dir.path().to_path_buf())
            .await
            .expect("should start c and evict a");
        let busy = jobs
            .start(&request("d", &["true"]), dir.path().to_path_buf())
            .await;
        let evicted = jobs
            .status(&JobId::new("a").expect("should accept"), 0)
            .await;

        assert!(matches!(busy, Err(JobError::TooMany(_))), "got {busy:?}");
        assert!(
            matches!(evicted, Err(JobError::NotFound(_))),
            "got {evicted:?}"
        );
        jobs.delete(&long.job_id).await.expect("should delete c");
    }

    #[test]
    fn buffer_keeps_valid_utf8_when_the_limit_cuts_a_character() {
        let mut buffer = Buffer {
            kept: Vec::new(),
            limit: 2,
            total: 0,
        };

        buffer.push("aé".as_bytes());
        let output = buffer.to_output();

        assert_eq!(output.content, Content::text("a"));
        assert!(output.truncated, "should flag the truncation");
        assert_eq!(output.total_bytes, 3);
    }
}
