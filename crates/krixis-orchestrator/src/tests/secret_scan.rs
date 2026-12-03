// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The `SecretScan` hard gate (issue #9): the stored patch goes to the sandbox agent, which runs
//! the scanner with its own argv and configuration.

use krixis_agent::ReplayClient;
use krixis_core::run::{Agent, EscalationReason, Limits, Phase};
use krixis_sandbox_agent::protocol::SecretFinding;
use similar_asserts::assert_eq;

use super::harness::{
    Harness, confident_decider, config, finish_coding, happy_replies, submit_plan, write_file,
};

#[test]
fn the_scan_reads_the_stored_patch_that_the_final_diff_gate_read() {
    // Arrange
    let harness = Harness::new(ReplayClient::new(happy_replies()), confident_decider());
    harness.start(config());

    // Act
    harness.run_to_rest();

    // Assert: the scan read the bytes stored for the iteration, not a new diff of the workspace.
    let stored = harness
        .artifacts
        .objects
        .borrow()
        .get("runs/krixis-loop-test/context/patch-1.patch")
        .cloned()
        .expect("the patch of the iteration should be stored");
    assert_eq!(*harness.sandbox.scanned.borrow(), vec![stored]);
    assert_eq!(
        harness.sandbox.calls_of("diff"),
        vec!["diff".to_owned()],
        "the scan should take no diff of its own"
    );
    assert!(
        harness
            .sandbox
            .calls_of("exec")
            .iter()
            .all(|call| !call.contains("gitleaks")),
        "the scan should run no command of the settings"
    );
}

#[test]
fn a_finding_sends_the_run_back_to_the_coder_with_the_rule_file_and_line() {
    // Arrange: the scanner finds a secret in every patch; one remediation round.
    let harness = Harness::new(
        ReplayClient::new(vec![
            submit_plan("toolu_plan"),
            write_file("toolu_write_1", "src/lib.rs", "pub fn greet() {}"),
            finish_coding("toolu_finish_1"),
            write_file("toolu_write_2", "src/lib.rs", "pub fn greet() -> u8 { 1 }"),
            finish_coding("toolu_finish_2"),
        ]),
        confident_decider(),
    );
    harness.sandbox.secrets.borrow_mut().push(SecretFinding {
        file: Some("src/lib.rs".to_owned()),
        line: Some(1),
        rule: "github-pat".to_owned(),
    });
    let mut config = config();
    config.limits = Limits {
        remediation_rounds: 1,
        ..config.limits
    };

    // Act
    harness.start(config);
    harness.run_to_rest();

    // Assert
    let snapshot = harness.snapshot();
    let run = snapshot.run.as_ref().expect("the run should exist");
    assert_eq!(
        run.phase(),
        Phase::Escalated(EscalationReason::RemediationRounds)
    );
    assert_eq!(harness.sandbox.calls_of("secret-scan").len(), 2);
    let context = snapshot.context.expect("the run should have a context");
    assert!(
        context
            .findings
            .iter()
            .any(|finding| finding.agent == Agent::Coder
                && finding.text.contains("SecretScan hard gate failed")
                && finding.text.contains("rule github-pat: src/lib.rs, line 1")),
        "the Coder should read the rule, the file and the line: {:?}",
        context.findings
    );
    assert!(
        harness
            .artifacts
            .keys()
            .iter()
            .all(|key| !key.contains("/patches/")),
        "no patch should be published: {:?}",
        harness.artifacts.keys()
    );
}

#[test]
fn a_scan_with_no_verdict_never_passes_and_the_run_escalates() {
    // Arrange
    let harness = Harness::new(ReplayClient::new(happy_replies()), confident_decider());
    harness.sandbox.scanner_down.set(true);
    harness.start(config());

    // Act
    harness.run_to_rest();

    // Assert: each attempt runs the scan again, then the retries run out.
    let snapshot = harness.snapshot();
    assert_eq!(
        snapshot.run.as_ref().map(krixis_core::run::Run::phase),
        Some(Phase::Escalated(EscalationReason::CommandRetries))
    );
    assert_eq!(harness.sandbox.calls_of("secret-scan").len(), 3);
    let last = snapshot
        .context
        .and_then(|context| context.last_error)
        .expect("the failure should be stored");
    assert!(
        last.message
            .contains("SecretScan hard gate gave no verdict"),
        "{last:?}"
    );
}
