// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The secret scan of the `SecretScan` hard gate: gitleaks on the lines that a patch adds.
//!
//! The control plane sends the patch of the iteration, the bytes that the final diff gate read and
//! that the pull request will carry. The agent reads the lines that it adds ([`crate::added`]),
//! and gives them to `gitleaks stdin`. It reads no file of the workspace, so the scan and the patch
//! never disagree, whatever the format, lint and test commands changed since.
//!
//! # What the scanner can be told
//!
//! The argv is fixed here, never taken from a request. Checked against `cmd/root.go`, `cmd/stdin.go`
//! and `detect/detect.go` of gitleaks v8.30.1:
//!
//! - `--config` names the configuration file of the image: the flag wins over the
//!   `GITLEAKS_CONFIG` and `GITLEAKS_CONFIG_TOML` variables and over a `.gitleaks.toml`. The
//!   environment is empty anyway.
//! - gitleaks reads a `.gitleaksignore` from `--gitleaks-ignore-path` and, with `stdin`, from its
//!   working directory. Both are the directory of the configuration, which must hold none.
//! - `--ignore-gitleaks-allow` turns off the `gitleaks:allow` comments, which would otherwise
//!   silence the finding of their line.
//! - No `--baseline-path` and no `--enable-rule`: every rule of the configuration applies.
//! - `--redact=100` replaces each secret with `REDACTED` in the report. The agent reads only the
//!   rule and the line of each finding, and drops the standard error of the scanner unread.
//! - `--exit-code 99` sets the exit code of a scan that finds secrets. An error exits with 1, an
//!   unknown flag with 126, a Go panic with 2: only 0 and 99 are verdicts.
//!
//! # Type sniffing
//!
//! gitleaks v8.30.1 checks the type of the first chunk of its input (`sources/file.go`), with
//! `h2non/filetype` v1.1.3. When the chunk looks like a program or an archive, such as text that
//! starts with `MZ`, `%PDF` or `BZh`, or holds `ustar` at byte 257, it skips the whole input and
//! reports nothing. The agent writes [`SNIFF_GUARD_LINES`] empty lines first: as many bytes as the
//! read buffer of gitleaks, 100 000, more than the farthest byte that a type matcher reads, 32 773
//! for ISO 9660. The check only runs while no newline was read, so it sees the guard and nothing
//! else.
//!
//! # Failing closed
//!
//! The scan gives a verdict, or a [`ScanError`]: never a pass by default. The scanner, its
//! configuration and their directories must belong to root and be writable by no one else, the
//! scanner must exit with 0 or 99 within its timeout, its report must parse and agree with its exit
//! code, and a pass needs the scanner to have read its whole input.

use core::time::Duration;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::process::Command;

use crate::added::{AddedLines, PatchError};
use crate::protocol::{RefusedFile, SecretFinding};

/// The version of gitleaks that the image of the sandbox installs.
pub const GITLEAKS_VERSION: &str = "8.30.1";

/// The exit code of a scan that finds secrets, distinct from every exit code of an error.
const LEAKS_EXIT_CODE: i32 = 99;

/// How many empty lines come before the added lines. See "Type sniffing" above.
pub const SNIFF_GUARD_LINES: usize = 100_000;

/// The guard, written before the added lines.
static SNIFF_GUARD: [u8; SNIFF_GUARD_LINES] = [b'\n'; SNIFF_GUARD_LINES];

/// The scanner, its configuration and its limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannerConfig {
    /// The gitleaks binary, an absolute path: never looked up in `PATH`.
    pub program: PathBuf,
    /// The configuration of gitleaks, an absolute path. Its directory is the working directory of
    /// the scanner, and where gitleaks looks for a `.gitleaksignore`: it must hold none.
    pub config: PathBuf,
    /// How long one scan may run. Then the scanner is killed.
    pub timeout: Duration,
    /// The largest report the agent reads, in bytes. A larger one is an error.
    pub report_limit: u64,
    /// Whether the scanner, its configuration and their directories must belong to root and be
    /// writable by no one else. Only tests turn it off: their files belong to whoever runs them.
    pub require_root: bool,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            program: PathBuf::from("/usr/local/bin/gitleaks"),
            config: PathBuf::from("/etc/krixis/gitleaks.toml"),
            timeout: Duration::from_secs(300),
            report_limit: 8 * 1024 * 1024,
            require_root: true,
        }
    }
}

/// Why a scan gave no verdict. No variant holds output of the scanner, which could hold a secret.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    /// The patch is not one that `git diff --binary --full-index --no-renames` writes.
    #[error("cannot read the patch: {0}")]
    Patch(#[from] PatchError),
    /// A file of the scanner is missing, unreadable, or could be changed by the sandbox user.
    #[error("{path:?} {reason}")]
    Unprotected {
        /// The file or the directory.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// The scanner could not start.
    #[error("the secret scanner did not start: {0}")]
    Spawn(#[source] io::Error),
    /// The scanner ran past its timeout, and was killed.
    #[error("the secret scanner ran past its timeout of {} ms, and was killed", .0.as_millis())]
    TimedOut(Duration),
    /// The scanner exited with a code that is not a verdict.
    #[error(
        "the secret scanner exited with code {0}: an error, not a verdict, since only 0 and \
         {LEAKS_EXIT_CODE} are verdicts. Its standard error is not kept, so that no secret leaks"
    )]
    ExitCode(i32),
    /// A signal ended the scanner.
    #[error("the secret scanner was killed by signal {0}")]
    Signaled(i32),
    /// The scanner exited with 0 before it read its whole input.
    #[error("the secret scanner exited with 0 before it read its whole input: {0}")]
    Unread(#[source] io::Error),
    /// The report is larger than the limit.
    #[error("the report of the secret scanner is larger than {0} bytes")]
    ReportTooLarge(u64),
    /// The report is not the JSON array of findings that gitleaks writes. Only the position of the
    /// error is kept, never the text around it.
    #[error(
        "the report of the secret scanner does not parse: {category} error at line {line}, \
         column {column}"
    )]
    Report {
        /// The kind of JSON error.
        category: String,
        /// The line of the error in the report.
        line: usize,
        /// The column of the error in the report.
        column: usize,
    },
    /// The exit code and the report disagree.
    #[error("the secret scanner exited with code {code}, but its report holds {findings} findings")]
    Inconsistent {
        /// The exit code.
        code: i32,
        /// How many findings the report holds.
        findings: usize,
    },
    /// The agent could not talk to the scanner.
    #[error("cannot run the secret scanner: {0}")]
    Io(#[source] io::Error),
}

/// The verdict of a scan, before the server adds its boot id and its duration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// How many lines the patch adds to text files.
    pub added_lines: u64,
    /// What the scanner found, sorted, each once.
    pub findings: Vec<SecretFinding>,
    /// The binary files that the patch creates or changes.
    pub refused: Vec<RefusedFile>,
}

/// One finding of the report: the rule and the line, nothing else. The other fields of gitleaks,
/// the secret and the match among them, are never read.
#[derive(Debug, Deserialize)]
struct ReportFinding {
    #[serde(rename = "RuleID")]
    rule: String,
    #[serde(rename = "StartLine")]
    start_line: i64,
}

/// What a file of the scanner must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
}

/// The secret scanner of one agent.
#[derive(Debug, Clone)]
pub struct Scanner {
    config: ScannerConfig,
}

impl Scanner {
    /// A scanner with `config`. Nothing is checked until the first scan.
    pub const fn new(config: ScannerConfig) -> Self {
        Self { config }
    }

    /// Scans the lines that `patch` adds.
    ///
    /// # Errors
    ///
    /// Returns a [`ScanError`] when the patch does not parse, a file of the scanner is not
    /// protected, or the scanner gives no verdict.
    pub async fn scan(&self, patch: &[u8]) -> Result<Scan, ScanError> {
        let added = AddedLines::read(patch)?;
        let directory = self.check_files()?;
        let report = self.run(&directory, added.text()).await?;
        let guard = u64::try_from(SNIFF_GUARD_LINES).unwrap_or(u64::MAX);
        let findings: BTreeSet<SecretFinding> = report
            .into_iter()
            .map(|finding| {
                let location = u64::try_from(finding.start_line)
                    .ok()
                    .and_then(|line| line.checked_sub(guard))
                    .and_then(|line| added.locate(line));
                SecretFinding {
                    file: location.map(|(file, _)| file.to_owned()),
                    line: location.map(|(_, line)| line),
                    rule: finding.rule,
                }
            })
            .collect();
        tracing::info!(
            added_lines = added.count(),
            findings = findings.len(),
            refused = added.refused().len(),
            "secret scan done"
        );
        Ok(Scan {
            added_lines: added.count(),
            findings: findings.into_iter().collect(),
            refused: added.refused().to_vec(),
        })
    }

    /// Checks the scanner, its configuration and their directories. Returns the directory of the
    /// configuration.
    fn check_files(&self) -> Result<PathBuf, ScanError> {
        let config = &self.config.config;
        self.check_in_directory(&self.config.program)?;
        let directory = self.check_in_directory(config)?;
        fs::File::open(config).map_err(|err| ScanError::Unprotected {
            path: config.clone(),
            reason: format!("cannot be read: {err}"),
        })?;
        let ignore = directory.join(".gitleaksignore");
        if fs::symlink_metadata(&ignore).is_ok() {
            return Err(ScanError::Unprotected {
                path: ignore,
                reason: "exists: the scanner would read it, and it can silence findings".to_owned(),
            });
        }
        Ok(directory)
    }

    /// Checks the file `path`, an absolute path, and its directory. Returns the directory.
    fn check_in_directory(&self, path: &Path) -> Result<PathBuf, ScanError> {
        let directory = path
            .parent()
            .filter(|_| path.is_absolute())
            .ok_or_else(|| ScanError::Unprotected {
                path: path.to_path_buf(),
                reason: "is not an absolute path to a file".to_owned(),
            })?;
        self.check(path, Kind::File)?;
        self.check(directory, Kind::Directory)?;
        Ok(directory.to_path_buf())
    }

    /// Checks that `path` is a `kind`, not a symbolic link, and, unless tests turned it off, that
    /// only root can change it.
    fn check(&self, path: &Path, kind: Kind) -> Result<(), ScanError> {
        let unprotected = |reason: String| ScanError::Unprotected {
            path: path.to_path_buf(),
            reason,
        };
        let metadata = fs::symlink_metadata(path)
            .map_err(|err| unprotected(format!("cannot be read: {err}")))?;
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            return Err(unprotected("is a symbolic link".to_owned()));
        }
        match kind {
            Kind::File if !file_type.is_file() => {
                return Err(unprotected("is not a regular file".to_owned()));
            }
            Kind::Directory if !file_type.is_dir() => {
                return Err(unprotected("is not a directory".to_owned()));
            }
            Kind::File | Kind::Directory => {}
        }
        if self.config.require_root {
            if metadata.uid() != 0 {
                return Err(unprotected(format!(
                    "belongs to uid {}, not to root",
                    metadata.uid()
                )));
            }
            if metadata.mode() & 0o022 != 0 {
                return Err(unprotected(format!(
                    "is writable by its group or by others (mode {:o})",
                    metadata.mode() & 0o7777
                )));
            }
        }
        Ok(())
    }

    /// The arguments of the scanner. See "What the scanner can be told" above.
    fn args(&self, directory: &Path) -> Vec<OsString> {
        let timeout = self.config.timeout.as_secs().max(1).to_string();
        let exit_code = LEAKS_EXIT_CODE.to_string();
        let mut args: Vec<OsString> = vec!["stdin".into(), "--config".into()];
        args.push(self.config.config.clone().into_os_string());
        args.push("--gitleaks-ignore-path".into());
        args.push(directory.as_os_str().to_owned());
        args.extend(
            [
                "--ignore-gitleaks-allow",
                "--redact=100",
                "--report-format",
                "json",
                "--report-path",
                "-",
                "--exit-code",
                exit_code.as_str(),
                "--max-target-megabytes",
                "0",
                "--no-banner",
                "--no-color",
                "--log-level",
                "error",
                "--timeout",
                timeout.as_str(),
            ]
            .map(OsString::from),
        );
        args
    }

    /// Runs the scanner on `text`, after the guard, and returns its findings.
    async fn run(&self, directory: &Path, text: &[u8]) -> Result<Vec<ReportFinding>, ScanError> {
        let mut child = Command::new(&self.config.program)
            .args(self.args(directory))
            .env_clear()
            .current_dir(directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(ScanError::Spawn)?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(ScanError::Io(io::Error::other(
                "the pipes of the scanner are missing",
            )));
        };
        let limit = self.config.report_limit;
        let ran = tokio::time::timeout(self.config.timeout, async {
            tokio::join!(
                feed(stdin, text),
                read_report(stdout, limit),
                discard(stderr),
                child.wait(),
            )
        })
        .await;
        // On a timeout, dropping the child kills it: `kill_on_drop` is set.
        let (fed, report, (), status) =
            ran.map_err(|_| ScanError::TimedOut(self.config.timeout))?;
        let status = status.map_err(ScanError::Io)?;
        let report = report
            .map_err(ScanError::Io)?
            .ok_or(ScanError::ReportTooLarge(limit))?;
        match (status.code(), status.signal()) {
            (Some(0), _) => {
                let findings = parse(&report)?;
                if !findings.is_empty() {
                    return Err(ScanError::Inconsistent {
                        code: 0,
                        findings: findings.len(),
                    });
                }
                fed.map_err(ScanError::Unread)?;
                Ok(findings)
            }
            (Some(LEAKS_EXIT_CODE), _) => {
                let findings = parse(&report)?;
                if findings.is_empty() {
                    return Err(ScanError::Inconsistent {
                        code: LEAKS_EXIT_CODE,
                        findings: 0,
                    });
                }
                Ok(findings)
            }
            (Some(code), _) => Err(ScanError::ExitCode(code)),
            (None, Some(signal)) => Err(ScanError::Signaled(signal)),
            (None, None) => Err(ScanError::Io(io::Error::other(format!(
                "unknown exit status {status}"
            )))),
        }
    }
}

/// Writes the guard, then `text`, then closes the input of the scanner.
async fn feed(mut stdin: impl AsyncWrite + Unpin, text: &[u8]) -> io::Result<()> {
    stdin.write_all(&SNIFF_GUARD).await?;
    stdin.write_all(text).await?;
    stdin.shutdown().await
}

/// Reads the report to its end. `None` when it is larger than `limit`: the rest is drained, so
/// that the scanner never blocks on a full pipe.
async fn read_report(
    mut stream: impl AsyncRead + Unpin,
    limit: u64,
) -> io::Result<Option<Vec<u8>>> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut kept = Vec::new();
    let mut overflow = false;
    let mut chunk = vec![0_u8; 8192];
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok((!overflow).then_some(kept));
        }
        if kept.len() + read > limit {
            overflow = true;
        } else {
            kept.extend_from_slice(&chunk[..read]);
        }
    }
}

/// Reads a stream to its end and drops it: the standard error of the scanner is never kept.
async fn discard(mut stream: impl AsyncRead + Unpin) {
    let mut chunk = vec![0_u8; 8192];
    while matches!(stream.read(&mut chunk).await, Ok(read) if read > 0) {}
}

/// The findings of a JSON report: an array, or `null` for none.
fn parse(report: &[u8]) -> Result<Vec<ReportFinding>, ScanError> {
    serde_json::from_slice::<Option<Vec<ReportFinding>>>(report)
        .map(Option::unwrap_or_default)
        .map_err(|err| ScanError::Report {
            category: format!("{:?}", err.classify()),
            line: err.line(),
            column: err.column(),
        })
}

#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};

    use similar_asserts::assert_eq;
    use tempfile::TempDir;

    use super::{GITLEAKS_VERSION, SNIFF_GUARD_LINES, Scan, ScanError, Scanner, ScannerConfig};
    use crate::protocol::SecretFinding;

    /// A patch that adds `lines` to a new file `path`.
    fn new_file(path: &str, lines: &[&str]) -> Vec<u8> {
        let body: String = lines.iter().map(|line| format!("+{line}\n")).collect();
        format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\nindex {}..{}\n--- /dev/null\n\
             +++ b/{path}\n@@ -0,0 +1,{} @@\n{body}",
            "0".repeat(40),
            "3".repeat(40),
            lines.len()
        )
        .into_bytes()
    }

    /// A fake gitleaks: a shell script in its own directory, next to an empty configuration.
    struct Fake {
        dir: TempDir,
        config: ScannerConfig,
    }

    impl Fake {
        fn new(script: &str) -> Self {
            let dir = tempfile::tempdir().expect("should create a directory");
            let program = dir.path().join("gitleaks");
            fs::write(&program, format!("#!/bin/sh\n{script}\n")).expect("should write");
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
                .expect("should make the script executable");
            let config = dir.path().join("gitleaks.toml");
            fs::write(&config, "[extend]\nuseDefault = true\n").expect("should write");
            Self {
                config: ScannerConfig {
                    program,
                    config,
                    timeout: Duration::from_secs(10),
                    report_limit: 64 * 1024,
                    require_root: false,
                },
                dir,
            }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        /// Scans `patch`, and retries a start that fails with ETXTBSY: another test may still hold
        /// the script open for writing, between its fork and its exec.
        async fn scan(&self, patch: &[u8]) -> Result<Scan, ScanError> {
            let scanner = Scanner::new(self.config.clone());
            for _ in 0..10 {
                match scanner.scan(patch).await {
                    Err(ScanError::Spawn(err)) if err.raw_os_error() == Some(26) => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    result => return result,
                }
            }
            scanner.scan(patch).await
        }
    }

    /// Whether an error is the one that a case expects.
    type Check = fn(&ScanError) -> bool;

    /// The line of the scanner input that holds line `line` of the added text.
    fn input_line(line: u64) -> u64 {
        u64::try_from(SNIFF_GUARD_LINES).expect("should fit") + line
    }

    #[test]
    fn the_image_installs_the_scanner_and_the_configuration_of_the_defaults() {
        let dockerfile = include_str!("../Dockerfile");
        let defaults = ScannerConfig::default();

        let archive = format!("/v{GITLEAKS_VERSION}/gitleaks_{GITLEAKS_VERSION}_linux_x64.tar.gz");
        let program = format!(
            "--chown=root:root --chmod=0755 /tmp/gitleaks {}",
            defaults.program.display()
        );
        let config = format!(
            "--chown=root:root --chmod=0444 crates/krixis-sandbox-agent/gitleaks.toml {}",
            defaults.config.display()
        );
        for expected in [archive, program, config] {
            assert!(
                dockerfile.contains(&expected),
                "the Dockerfile should hold {expected:?}"
            );
        }
        assert!(defaults.require_root, "the agent should check the owner");
    }

    #[tokio::test]
    async fn an_empty_report_with_exit_0_passes() {
        for report in ["[]", "null"] {
            let fake = Fake::new(&format!("cat > /dev/null\necho '{report}'\nexit 0"));

            let scan = fake
                .scan(&new_file("a.txt", &["hello"]))
                .await
                .expect("should scan");

            assert_eq!(
                scan,
                Scan {
                    added_lines: 1,
                    findings: Vec::new(),
                    refused: Vec::new(),
                },
                "report {report}"
            );
        }
    }

    #[tokio::test]
    async fn reports_each_finding_by_file_line_and_rule_never_by_value() {
        // Arrange: the added text is an empty line, then the three lines of a.txt.
        let script = format!(
            "cat > /dev/null\nprintf '%s' '[{{\"RuleID\":\"fake-rule\",\"StartLine\":{},\
             \"Secret\":\"REDACTED\",\"Match\":\"m\"}},{{\"RuleID\":\"fake-rule\",\"StartLine\":{},\
             \"Secret\":\"REDACTED\"}},{{\"RuleID\":\"other\",\"StartLine\":7}}]'\nexit 99",
            input_line(3),
            input_line(3),
        );
        let fake = Fake::new(&script);

        // Act
        let scan = fake
            .scan(&new_file("src/a.rs", &["one", "two", "three"]))
            .await
            .expect("should scan");

        // Assert
        assert_eq!(
            scan.findings,
            vec![
                SecretFinding {
                    file: None,
                    line: None,
                    rule: "other".to_owned(),
                },
                SecretFinding {
                    file: Some("src/a.rs".to_owned()),
                    line: Some(2),
                    rule: "fake-rule".to_owned(),
                },
            ]
        );
    }

    #[tokio::test]
    async fn runs_with_fixed_arguments_an_empty_environment_and_the_guard() {
        // Arrange
        let fake = Fake::new("");
        let script = format!(
            "printf '%s\\n' \"$@\" > {args}\nenv > {env}\npwd -P > {pwd}\ncat > {input}\necho '[]'",
            args = fake.path("args").display(),
            env = fake.path("env").display(),
            pwd = fake.path("pwd").display(),
            input = fake.path("input").display(),
        );
        fs::write(&fake.config.program, format!("#!/bin/sh\n{script}\n")).expect("should write");

        // Act
        fake.scan(&new_file("a.txt", &["x"]))
            .await
            .expect("should scan");

        // Assert
        let dir = fs::canonicalize(fake.dir.path()).expect("should canonicalize");
        let args = fs::read_to_string(fake.path("args")).expect("should read the arguments");
        let expected = [
            "stdin".to_owned(),
            "--config".to_owned(),
            fake.config.config.display().to_string(),
            "--gitleaks-ignore-path".to_owned(),
            fake.dir.path().display().to_string(),
            "--ignore-gitleaks-allow".to_owned(),
            "--redact=100".to_owned(),
            "--report-format".to_owned(),
            "json".to_owned(),
            "--report-path".to_owned(),
            "-".to_owned(),
            "--exit-code".to_owned(),
            "99".to_owned(),
            "--max-target-megabytes".to_owned(),
            "0".to_owned(),
            "--no-banner".to_owned(),
            "--no-color".to_owned(),
            "--log-level".to_owned(),
            "error".to_owned(),
            "--timeout".to_owned(),
            "10".to_owned(),
        ];
        assert_eq!(args.lines().collect::<Vec<_>>(), expected);
        let env = fs::read_to_string(fake.path("env")).expect("should read the environment");
        for name in env.lines().filter_map(|line| line.split('=').next()) {
            assert!(
                ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
                "the scanner should not inherit {name}"
            );
        }
        let pwd = fs::read_to_string(fake.path("pwd")).expect("should read the directory");
        assert_eq!(Path::new(pwd.trim_end()), dir);
        let input = fs::read(fake.path("input")).expect("should read the input");
        let (guard, text) = input.split_at(SNIFF_GUARD_LINES);
        assert!(
            guard.iter().all(|byte| *byte == b'\n'),
            "the input should start with the guard"
        );
        assert_eq!(text, b"\nx\n");
    }

    #[tokio::test]
    async fn refuses_a_binary_file_even_when_the_text_is_clean() {
        let fake = Fake::new("cat > /dev/null\necho '[]'");
        let patch = format!(
            "diff --git a/k.bin b/k.bin\nnew file mode 100644\nindex {}..{}\nGIT binary patch\n\
             literal 3\nKcmZQzWB>pF00961\n\nliteral 0\nHcmV?d00001\n\n",
            "0".repeat(40),
            "4".repeat(40)
        );

        let scan = fake.scan(patch.as_bytes()).await.expect("should scan");

        assert_eq!(scan.refused.len(), 1);
        assert_eq!(scan.refused[0].file, "k.bin");
        assert!(scan.findings.is_empty(), "should find nothing");
    }

    #[tokio::test]
    async fn fails_closed_when_the_scanner_gives_no_verdict() {
        let patch = new_file("a.txt", &["hello"]);
        let cases: [(&str, Check); 9] = [
            ("cat > /dev/null\nexit 1", |err| {
                matches!(err, ScanError::ExitCode(1))
            }),
            ("cat > /dev/null\nexit 126", |err| {
                matches!(err, ScanError::ExitCode(126))
            }),
            ("cat > /dev/null\necho 'not json'", |err| {
                matches!(err, ScanError::Report { .. })
            }),
            (
                "cat > /dev/null\necho '[{\"RuleID\":\"r\",\"StartLine\":1}]'\nexit 0",
                |err| matches!(err, ScanError::Inconsistent { code: 0, .. }),
            ),
            ("cat > /dev/null\necho '[]'\nexit 99", |err| {
                matches!(err, ScanError::Inconsistent { code: 99, .. })
            }),
            ("echo '[]'\nexit 0", |err| {
                matches!(err, ScanError::Unread(_))
            }),
            ("cat > /dev/null\nkill -9 $$", |err| {
                matches!(err, ScanError::Signaled(9))
            }),
            (
                "cat > /dev/null\nhead -c 100000 /dev/zero | tr '\\0' ' '\nexit 99",
                |err| matches!(err, ScanError::ReportTooLarge(_)),
            ),
            ("exec sleep 30", |err| matches!(err, ScanError::TimedOut(_))),
        ];

        for (script, expected) in cases {
            let mut fake = Fake::new(script);
            fake.config.timeout = Duration::from_millis(500);

            let result = fake.scan(&patch).await;

            let err = result.expect_err(&format!("script {script:?} should fail closed"));
            assert!(expected(&err), "script {script:?} gave {err:?}");
        }
    }

    #[tokio::test]
    async fn fails_closed_when_a_file_of_the_scanner_is_missing_or_unprotected() {
        let patch = new_file("a.txt", &["hello"]);
        let missing = Fake::new("echo '[]'");
        fs::remove_file(&missing.config.program).expect("should remove the scanner");
        let relative = {
            let mut fake = Fake::new("echo '[]'");
            fake.config.program = PathBuf::from("gitleaks");
            fake
        };
        let no_config = Fake::new("echo '[]'");
        fs::remove_file(&no_config.config.config).expect("should remove the configuration");
        let ignore = Fake::new("echo '[]'");
        fs::write(ignore.path(".gitleaksignore"), ":fake-rule:1\n").expect("should write");
        let not_root = {
            let mut fake = Fake::new("echo '[]'");
            fs::set_permissions(&fake.config.config, fs::Permissions::from_mode(0o666))
                .expect("should open the configuration to everyone");
            fake.config.require_root = true;
            fake
        };

        for (name, fake) in [
            ("missing scanner", missing),
            ("relative scanner", relative),
            ("missing configuration", no_config),
            ("a .gitleaksignore", ignore),
            ("not owned by root", not_root),
        ] {
            let result = fake.scan(&patch).await;

            assert!(
                matches!(result, Err(ScanError::Unprotected { .. })),
                "{name} should fail closed, got {result:?}"
            );
        }
    }

    #[tokio::test]
    async fn refuses_a_patch_that_git_never_writes() {
        let fake = Fake::new("cat > /dev/null\necho '[]'");

        let result = fake.scan(b"not a patch\n").await;

        assert!(matches!(result, Err(ScanError::Patch(_))), "got {result:?}");
    }
}
