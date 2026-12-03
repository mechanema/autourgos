// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The binary-safe patch of the workspace, computed by Git.
//!
//! The Git directory lives in the state directory of the agent, outside the workspace, so the
//! file operations of the protocol cannot reach it. The baseline is a tree object, written from a
//! private index, so no commit and no identity are needed.
//!
//! Git runs with an empty environment: no system or global configuration, no hooks, no external
//! diff driver and no text conversion. The patch does not depend on the machine.
//!
//! The patch is untrusted output of the sandbox, like any other: the final diff gate of the
//! control plane checks it again. Jobs run as the same user as the agent, so a job can still
//! change the Git directory, its configuration included. Running the agent and the jobs as two
//! users would close that gap.
//!
//! The patch follows the workspace `.gitignore` files: ignored files, such as build output, are
//! not in it. A directory that holds a `.git` is an embedded repository for Git: with a commit it
//! becomes a gitlink, which the final diff gate refuses, and without a commit the diff fails.

use core::time::Duration;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncRead, AsyncReadExt as _};
use tokio::process::Command;
use tokio::sync::Mutex;

/// How long one Git command may run.
const GIT_TIMEOUT: Duration = Duration::from_secs(300);

/// How many bytes of Git's standard error an error keeps.
const STDERR_LIMIT: u64 = 16 * 1024;

/// Why a baseline or a patch failed.
#[derive(Debug, thiserror::Error)]
pub enum DiffError {
    /// No baseline was recorded since the agent started.
    #[error("no baseline: record one with POST /v1/diff/baseline first")]
    NoBaseline,
    /// The patch is larger than the limit.
    #[error("the patch is larger than {0} bytes")]
    TooLarge(u64),
    /// A Git command failed.
    #[error("git {command} failed: {message}")]
    Git {
        /// The Git subcommand.
        command: &'static str,
        /// Git's standard error, or the I/O error.
        message: String,
    },
}

/// The baseline and the patches of one workspace.
#[derive(Debug)]
pub struct Differ {
    git_dir: PathBuf,
    index: PathBuf,
    work_tree: PathBuf,
    /// The tree id of the baseline. The lock also serializes the Git commands, which share the
    /// index.
    baseline: Mutex<Option<String>>,
}

impl Differ {
    /// A differ for `work_tree`, that keeps its Git directory in `state_dir`.
    pub fn new(state_dir: &Path, work_tree: &Path) -> Self {
        let git_dir = state_dir.join("baseline.git");
        Self {
            index: git_dir.join("krixis-index"),
            git_dir,
            work_tree: work_tree.to_path_buf(),
            baseline: Mutex::new(None),
        }
    }

    /// Records the workspace as it is now as the baseline, and returns its tree id.
    ///
    /// # Errors
    ///
    /// Returns [`DiffError::Git`] when Git fails.
    pub async fn record_baseline(&self) -> Result<String, DiffError> {
        let mut baseline = self.baseline.lock().await;
        if !self.git_dir.join("HEAD").exists() {
            self.run("init", &["init", "--quiet"]).await?;
        }
        if self.index.exists() {
            std::fs::remove_file(&self.index).map_err(|err| DiffError::Git {
                command: "add",
                message: format!("cannot reset the index: {err}"),
            })?;
        }
        self.run("add", &["add", "--all"]).await?;
        let tree = self.run("write-tree", &["write-tree"]).await?;
        let tree = String::from_utf8_lossy(&tree).trim().to_owned();
        tracing::info!(%tree, "baseline recorded");
        *baseline = Some(tree.clone());
        Ok(tree)
    }

    /// The patch from the baseline to the workspace as it is now.
    ///
    /// # Errors
    ///
    /// Returns [`DiffError::NoBaseline`] before the first baseline, [`DiffError::TooLarge`]
    /// when the patch is larger than `max_bytes`, and [`DiffError::Git`] when Git fails.
    pub async fn diff(&self, max_bytes: u64) -> Result<Vec<u8>, DiffError> {
        let baseline = self.baseline.lock().await;
        let tree = baseline.as_deref().ok_or(DiffError::NoBaseline)?;
        self.run("add", &["add", "--all"]).await?;

        let git_error = |message: String| DiffError::Git {
            command: "diff",
            message,
        };
        let mut child = self
            .git()
            .args([
                "diff",
                "--cached",
                "--binary",
                "--full-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                tree,
                "--",
            ])
            .spawn()
            .map_err(|err| git_error(err.to_string()))?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(git_error("the output pipes are missing".to_owned()));
        };
        // Standard error is drained to its end, so Git never blocks on it.
        let stderr = tokio::spawn(read_prefix(stderr, STDERR_LIMIT, Drain::ToEnd));
        let patch = tokio::time::timeout(
            GIT_TIMEOUT,
            read_prefix(stdout, max_bytes.saturating_add(1), Drain::UpToLimit),
        )
        .await
        .map_err(|_| git_error("timed out".to_owned()))?;
        if u64::try_from(patch.len()).unwrap_or(u64::MAX) > max_bytes {
            // Dropping the child kills it: `kill_on_drop` is set.
            stderr.abort();
            return Err(DiffError::TooLarge(max_bytes));
        }
        let status = tokio::time::timeout(GIT_TIMEOUT, child.wait())
            .await
            .map_err(|_| git_error("timed out".to_owned()))?
            .map_err(|err| git_error(err.to_string()))?;
        if !status.success() {
            let stderr = stderr.await.unwrap_or_default();
            return Err(git_error(
                String::from_utf8_lossy(&stderr).trim().to_owned(),
            ));
        }
        Ok(patch)
    }

    /// A Git command on the work tree and the private Git directory and index.
    fn git(&self) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.work_tree)
            .env("GIT_INDEX_FILE", &self.index)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.autocrlf=false",
            ])
            .current_dir(&self.work_tree)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    /// Runs a Git command to its end, and returns its standard output.
    async fn run(&self, name: &'static str, args: &[&str]) -> Result<Vec<u8>, DiffError> {
        let git_error = |message: String| DiffError::Git {
            command: name,
            message,
        };
        let output = tokio::time::timeout(GIT_TIMEOUT, self.git().args(args).output())
            .await
            .map_err(|_| git_error("timed out".to_owned()))?
            .map_err(|err| git_error(err.to_string()))?;
        if !output.status.success() {
            return Err(git_error(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        Ok(output.stdout)
    }
}

/// Where [`read_prefix`] stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drain {
    /// At the limit: the caller kills the writer.
    UpToLimit,
    /// At the end of the stream, past the limit, so the writer never blocks.
    ToEnd,
}

/// Reads a stream and keeps its first `limit` bytes.
async fn read_prefix(mut stream: impl AsyncRead + Unpin, limit: u64, drain: Drain) -> Vec<u8> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut kept = Vec::new();
    let mut chunk = vec![0_u8; 8192];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return kept,
            Ok(read) => {
                let room = limit.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..read.min(room)]);
                if room < read && drain == Drain::UpToLimit {
                    return kept;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;
    use std::process::Command;

    use similar_asserts::assert_eq;
    use tempfile::TempDir;

    use super::{DiffError, Differ};
    use crate::added::AddedLines;

    struct Fixture {
        _state: TempDir,
        work: TempDir,
        differ: Differ,
    }

    impl Fixture {
        fn new() -> Self {
            let state = tempfile::tempdir().expect("should create the state directory");
            let work = tempfile::tempdir().expect("should create the workspace");
            let differ = Differ::new(state.path(), work.path());
            Self {
                _state: state,
                work,
                differ,
            }
        }

        fn ws(&self) -> &Path {
            self.work.path()
        }
    }

    /// Runs Git without the configuration of the machine, as the agent does.
    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(dir)
            .status()
            .expect("should run git");
        assert!(status.success(), "git {args:?} should succeed");
    }

    #[tokio::test]
    async fn diff_needs_a_baseline() {
        let fixture = Fixture::new();

        let result = fixture.differ.diff(1024).await;

        assert!(
            matches!(result, Err(DiffError::NoBaseline)),
            "got {result:?}"
        );
    }

    #[tokio::test]
    async fn no_change_is_an_empty_patch() {
        let fixture = Fixture::new();
        fs::write(fixture.ws().join("a.txt"), "a\n").expect("should write");
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");

        let patch = fixture.differ.diff(1024).await.expect("should diff");

        assert!(
            patch.is_empty(),
            "should be empty: {}",
            String::from_utf8_lossy(&patch)
        );
    }

    #[tokio::test]
    async fn patch_applies_to_the_baseline_and_carries_binary_files() {
        let fixture = Fixture::new();
        let binary: Vec<u8> = (0_u8..=255).cycle().take(4096).collect();
        fs::write(fixture.ws().join("a.txt"), "one\ntwo\n").expect("should write");
        fs::write(fixture.ws().join("gone.txt"), "bye\n").expect("should write");
        fs::write(fixture.ws().join("blob.bin"), &binary).expect("should write");
        let copy = tempfile::tempdir().expect("should create the copy");
        for name in ["a.txt", "gone.txt", "blob.bin"] {
            fs::copy(fixture.ws().join(name), copy.path().join(name)).expect("should copy");
        }
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");
        fs::write(fixture.ws().join("a.txt"), "one\n2\n").expect("should write");
        fs::remove_file(fixture.ws().join("gone.txt")).expect("should remove");
        fs::create_dir(fixture.ws().join("sub")).expect("should create sub");
        fs::write(fixture.ws().join("sub/new.txt"), "new\n").expect("should write");
        let changed: Vec<u8> = binary.iter().rev().copied().collect();
        fs::write(fixture.ws().join("blob.bin"), &changed).expect("should write");

        let patch = fixture.differ.diff(1024 * 1024).await.expect("should diff");
        let patch_file = copy.path().join("change.patch");
        fs::write(&patch_file, &patch).expect("should write the patch");
        git(copy.path(), &["apply", "--binary", "change.patch"]);

        let text = String::from_utf8_lossy(&patch);
        assert!(
            text.contains("GIT binary patch"),
            "should carry the binary file: {text}"
        );
        assert!(
            text.contains("deleted file mode"),
            "should delete gone.txt: {text}"
        );
        assert_eq!(
            fs::read_to_string(copy.path().join("a.txt")).expect("should read"),
            "one\n2\n"
        );
        assert_eq!(
            fs::read_to_string(copy.path().join("sub/new.txt")).expect("should read"),
            "new\n"
        );
        assert!(
            !copy.path().join("gone.txt").exists(),
            "should delete gone.txt"
        );
        assert_eq!(
            fs::read(copy.path().join("blob.bin")).expect("should read"),
            changed
        );
    }

    #[tokio::test]
    async fn the_secret_scan_reads_the_patch_that_git_writes() {
        // Arrange: every kind of change that the scan must read or skip.
        let fixture = Fixture::new();
        fs::write(fixture.ws().join("a.txt"), "one\ntwo\nthree\n").expect("should write");
        fs::write(fixture.ws().join("gone.txt"), "bye\n").expect("should write");
        fs::write(fixture.ws().join("run.sh"), "echo hi\n").expect("should write");
        fs::write(fixture.ws().join("end.txt"), "first\nlast").expect("should write");
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");
        fs::write(fixture.ws().join("a.txt"), "one\n2\nthree\n").expect("should write");
        fs::write(fixture.ws().join("my notes.txt"), "note one\nnote two\n").expect("should write");
        fs::write(fixture.ws().join("caf\u{e9}.txt"), "bonjour\n").expect("should write");
        fs::remove_file(fixture.ws().join("gone.txt")).expect("should remove");
        fs::set_permissions(
            fixture.ws().join("run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .expect("should make the script executable");
        let binary: Vec<u8> = (0_u8..=255).cycle().take(2048).collect();
        fs::write(fixture.ws().join("blob.bin"), binary).expect("should write");
        fs::write(fixture.ws().join("end.txt"), "first\nchanged").expect("should write");

        // Act
        let patch = fixture.differ.diff(1024 * 1024).await.expect("should diff");
        let added = AddedLines::read(&patch).expect("should read the patch that git writes");

        // Assert
        let lines = u64::try_from(added.text().iter().filter(|byte| **byte == b'\n').count())
            .expect("should fit");
        let located: Vec<(&str, u64)> = (1..=lines).filter_map(|line| added.locate(line)).collect();
        assert_eq!(
            located,
            vec![
                ("a.txt", 2),
                ("\"caf\\303\\251.txt\"", 1),
                ("end.txt", 2),
                ("my notes.txt", 1),
                ("my notes.txt", 2),
            ]
        );
        assert_eq!(added.count(), 5);
        let refused: Vec<&str> = added
            .refused()
            .iter()
            .map(|file| file.file.as_str())
            .collect();
        assert_eq!(refused, vec!["blob.bin"]);
    }

    #[tokio::test]
    async fn follows_the_gitignore_of_the_workspace() {
        let fixture = Fixture::new();
        fs::write(fixture.ws().join(".gitignore"), "target/\n").expect("should write");
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");
        fs::create_dir(fixture.ws().join("target")).expect("should create target");
        fs::write(fixture.ws().join("target/out.o"), "build output").expect("should write");

        let patch = fixture.differ.diff(1024).await.expect("should diff");

        assert!(
            patch.is_empty(),
            "should ignore target/: {}",
            String::from_utf8_lossy(&patch)
        );
    }

    #[tokio::test]
    async fn refuses_a_patch_larger_than_the_limit() {
        let fixture = Fixture::new();
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");
        fs::write(fixture.ws().join("big.txt"), "x\n".repeat(10_000)).expect("should write");

        let result = fixture.differ.diff(100).await;

        assert!(
            matches!(result, Err(DiffError::TooLarge(100))),
            "got {result:?}"
        );
    }

    #[tokio::test]
    async fn a_nested_repository_with_a_commit_becomes_a_gitlink() {
        let fixture = Fixture::new();
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");
        let nested = fixture.ws().join("nested");
        fs::create_dir(&nested).expect("should create nested");
        git(&nested, &["init", "--quiet"]);
        git(
            &nested,
            &["commit", "--quiet", "--allow-empty", "-m", "nested"],
        );

        let patch = fixture.differ.diff(1024 * 1024).await.expect("should diff");

        let text = String::from_utf8_lossy(&patch);
        assert!(
            text.contains("new file mode 160000"),
            "should add a gitlink: {text}"
        );
    }

    #[tokio::test]
    async fn a_nested_repository_without_a_commit_fails_the_diff() {
        let fixture = Fixture::new();
        fixture
            .differ
            .record_baseline()
            .await
            .expect("should record the baseline");
        let nested = fixture.ws().join("nested");
        fs::create_dir(&nested).expect("should create nested");
        git(&nested, &["init", "--quiet"]);

        let result = fixture.differ.diff(1024 * 1024).await;

        let Err(DiffError::Git { message, .. }) = result else {
            panic!("should fail, got {result:?}");
        };
        assert!(
            message.contains("nested"),
            "should name the directory: {message}"
        );
    }
}
