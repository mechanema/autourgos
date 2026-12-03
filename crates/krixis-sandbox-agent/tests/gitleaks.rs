// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The secret scan with the real gitleaks, the version that the image of the sandbox installs.
//!
//! Every test is ignored by default: CI does not install gitleaks, and a test never downloads it.
//! Run them with the binary of the release:
//!
//! ```text
//! KRIXIS_GITLEAKS=/path/to/gitleaks cargo test -p krixis-sandbox-agent --test gitleaks -- --ignored
//! ```
//!
//! A test fails, never skips, when `KRIXIS_GITLEAKS` is missing or names another version.
//!
//! The fake secret is built at run time, so that the secret hooks of this repository do not flag
//! this file.

use std::env;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use krixis_sandbox_agent::protocol::SecretFinding;
use krixis_sandbox_agent::scan::{GITLEAKS_VERSION, Scan, Scanner, ScannerConfig};
use similar_asserts::assert_eq;
use tempfile::TempDir;

/// The configuration that the image installs.
const CONFIG: &str = include_str!("../gitleaks.toml");

/// The real gitleaks, with the configuration of the image in a directory of its own. The files
/// belong to whoever runs the test, so the check of their owner is off.
struct Real {
    dir: TempDir,
    program: PathBuf,
    scanner: Scanner,
}

impl Real {
    fn new() -> Self {
        let program = env::var_os("KRIXIS_GITLEAKS")
            .map(PathBuf::from)
            .expect("KRIXIS_GITLEAKS should name the gitleaks binary");
        let program = fs::canonicalize(program).expect("should find the gitleaks binary");
        let version = Command::new(&program)
            .arg("version")
            .output()
            .expect("should run gitleaks version");
        assert_eq!(
            String::from_utf8_lossy(&version.stdout).trim(),
            GITLEAKS_VERSION,
            "KRIXIS_GITLEAKS should be the version of the image"
        );
        let dir = tempfile::tempdir().expect("should create a directory");
        let config = dir.path().join("gitleaks.toml");
        fs::write(&config, CONFIG).expect("should write the configuration");
        let scanner = Scanner::new(ScannerConfig {
            program: program.clone(),
            config,
            require_root: false,
            ..ScannerConfig::default()
        });
        Self {
            dir,
            program,
            scanner,
        }
    }

    async fn scan(&self, patch: &str) -> Scan {
        self.scanner
            .scan(patch.as_bytes())
            .await
            .expect("should scan")
    }
}

/// A GitHub personal access token in the format of the `github-pat` rule of gitleaks: `ghp_` and
/// 36 letters or digits, with enough entropy. Built at run time, never written in a file.
fn fake_token() -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut token = String::from("gh");
    token.push_str("p_");
    for _ in 0..36 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let index = usize::try_from(state >> 58).expect("should fit") % ALPHABET.len();
        token.push(char::from(ALPHABET[index]));
    }
    token
}

/// A patch that adds `lines` to a new file `path`.
fn new_file(path: &str, lines: &[String]) -> String {
    let body: String = lines.iter().map(|line| format!("+{line}\n")).collect();
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\nindex {}..{}\n--- /dev/null\n\
         +++ b/{path}\n@@ -0,0 +1,{} @@\n{body}",
        "0".repeat(40),
        "5".repeat(40),
        lines.len()
    )
}

fn finding(file: &str, line: u64) -> SecretFinding {
    SecretFinding {
        file: Some(file.to_owned()),
        line: Some(line),
        rule: "github-pat".to_owned(),
    }
}

#[test]
fn the_shipped_configuration_only_extends_the_default_rules() {
    let settings: Vec<&str> = CONFIG
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();

    assert_eq!(
        settings,
        vec![
            "title = \"krixis secret scan\"",
            "[extend]",
            "useDefault = true"
        ]
    );
}

#[tokio::test]
#[ignore = "needs gitleaks 8.30.1: set KRIXIS_GITLEAKS to its path"]
async fn an_added_secret_fails_and_the_report_never_holds_its_value() {
    // Arrange
    let real = Real::new();
    let token = fake_token();
    let patch = new_file(
        "src/config.rs",
        &[
            "pub fn token() -> &'static str {".to_owned(),
            format!("    \"{token}\""),
            "}".to_owned(),
        ],
    );

    // Act
    let scan = real.scan(&patch).await;

    // Assert
    assert_eq!(scan.findings, vec![finding("src/config.rs", 2)]);
    let report = format!(
        "{scan:?} {}",
        serde_json::to_string(&scan.findings).expect("should serialize")
    );
    assert!(
        !report.contains(&token),
        "the report should never hold the secret"
    );
}

#[tokio::test]
#[ignore = "needs gitleaks 8.30.1: set KRIXIS_GITLEAKS to its path"]
async fn an_allow_marker_does_not_silence_the_scan() {
    let real = Real::new();
    let patch = new_file(
        "src/lib.rs",
        &[format!(
            "const TOKEN: &str = \"{}\"; // gitleaks:allow",
            fake_token()
        )],
    );

    let scan = real.scan(&patch).await;

    assert_eq!(scan.findings, vec![finding("src/lib.rs", 1)]);
}

#[tokio::test]
#[ignore = "needs gitleaks 8.30.1: set KRIXIS_GITLEAKS to its path"]
async fn a_secret_in_context_or_removed_lines_passes() {
    // Arrange: the secret is already in the repository; the patch only changes the line after it.
    let real = Real::new();
    let token = fake_token();
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex {}..{} 100644\n--- a/src/lib.rs\n\
         +++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n const OLD: &str = \"{token}\";\n-const GONE: &str \
         = \"{token}\";\n+const ADDED: u32 = 1;\n fn main() {{}}\n",
        "1".repeat(40),
        "2".repeat(40)
    );

    // Act
    let scan = real.scan(&patch).await;

    // Assert
    assert_eq!(scan.added_lines, 1);
    assert_eq!(scan.findings, Vec::<SecretFinding>::new());
}

#[tokio::test]
#[ignore = "needs gitleaks 8.30.1: set KRIXIS_GITLEAKS to its path"]
async fn content_that_looks_like_a_program_or_an_archive_is_still_scanned() {
    let real = Real::new();
    let token = fake_token();
    let iso = format!("{}CD001", "a".repeat(32_768));
    let tar = format!("{}ustar", "a".repeat(256));
    for first in [
        "MZ",
        "%PDF-1.7",
        "BZh91AY&SY",
        "{\\rtf1",
        "%!PS",
        tar.as_str(),
        iso.as_str(),
    ] {
        let patch = new_file(
            "notes.txt",
            &[first.to_owned(), format!("token = \"{token}\"")],
        );

        let scan = real.scan(&patch).await;

        assert_eq!(
            scan.findings,
            vec![finding("notes.txt", 2)],
            "content that starts with {:?} should be scanned",
            first.get(..12).unwrap_or(first)
        );
    }
}

#[tokio::test]
#[ignore = "needs gitleaks 8.30.1: set KRIXIS_GITLEAKS to its path"]
async fn a_large_patch_is_scanned_to_its_end() {
    // Arrange: more than one read buffer of gitleaks, 100 000 bytes, in several files.
    let real = Real::new();
    let filler: Vec<String> = (0..2_000)
        .map(|line| format!("let value_{line} = {line};"))
        .collect();
    let mut last = filler.clone();
    last.push(format!("let token = \"{}\";", fake_token()));
    let patch = format!(
        "{}{}{}",
        new_file("a.rs", &filler),
        new_file("b.rs", &filler),
        new_file("c.rs", &last)
    );

    // Act
    let scan = real.scan(&patch).await;

    // Assert
    assert_eq!(scan.added_lines, 6_001);
    assert_eq!(scan.findings, vec![finding("c.rs", 2_001)]);
}

/// Why the agent writes a guard before the added lines: without it, gitleaks skips an input that
/// starts like a program, and reports nothing. If this test fails, the type check of gitleaks
/// changed: read `sources/file.go` of the new version again.
#[test]
#[ignore = "needs gitleaks 8.30.1: set KRIXIS_GITLEAKS to its path"]
fn without_the_guard_gitleaks_skips_input_that_starts_like_a_program() {
    let real = Real::new();
    let config = real.dir.path().join("gitleaks.toml");
    let mut child = Command::new(&real.program)
        .args([
            "stdin",
            "--no-banner",
            "--report-format",
            "json",
            "--report-path",
            "-",
        ])
        .arg("--config")
        .arg(&config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("should start gitleaks");
    let input = format!("MZ\ntoken = \"{}\"\n", fake_token());
    child
        .stdin
        .take()
        .expect("should have a standard input")
        .write_all(input.as_bytes())
        .expect("should write the input");

    let output = child.wait_with_output().expect("should run gitleaks");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "[]");
}
