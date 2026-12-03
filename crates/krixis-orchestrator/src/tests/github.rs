// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Commands whose issue is not done yet fail clearly: `WriteGitHub` (issues #14 and #7), and a
//! `clarify` outcome while GitHub writes are off.

use krixis_agent::ReplayClient;
use krixis_core::run::{CloseReason, EscalationReason, Phase, RunConfig};
use similar_asserts::assert_eq;

use super::harness::{Harness, config, decider_with};

/// A triage that asks the requester a question: `TRIAGE-03 = false @ 0.92`, example T-7.
fn clarifying_harness() -> Harness<ReplayClient, krixis_decider::MockDecider> {
    Harness::new(
        ReplayClient::new(Vec::new()),
        decider_with("TRIAGE-03", false, 0.92),
    )
}

#[test]
fn write_github_fails_with_a_clear_error_and_never_silently() {
    // Arrange: GitHub writes on, so the question is a GitHub comment.
    let harness = clarifying_harness();
    harness.start(RunConfig {
        github_writes: true,
        ..config()
    });

    // Act
    let reports = harness.run_to_rest();

    // Assert: the question fails until its retries run out, then the notice of the escalation
    // fails the same way, and the run stops there.
    let failures: Vec<_> = reports
        .iter()
        .flat_map(|report| report.failures.iter())
        .collect();
    assert_eq!(
        failures.len(),
        6,
        "three attempts of the question, three of the notice"
    );
    assert!(
        failures
            .iter()
            .all(|failure| failure.message.starts_with(crate::github::WRITES_OFF)),
        "{failures:?}"
    );
    let snapshot = harness.snapshot();
    assert_eq!(
        snapshot.run.as_ref().map(krixis_core::run::Run::phase),
        Some(Phase::Escalated(EscalationReason::CommandRetries))
    );
    assert!(snapshot.dispatches.is_empty(), "nothing should wait");
    assert!(snapshot.schedule.is_empty(), "no row should be left");
    let last = snapshot
        .context
        .and_then(|context| context.last_error)
        .expect("the last failure should be stored");
    assert!(
        last.message.contains("#14") && last.message.contains("#7"),
        "{last:?}"
    );
}

#[test]
fn with_github_writes_off_the_question_is_stored_and_the_run_closes() {
    // Arrange
    let harness = clarifying_harness();
    harness.start(config());

    // Act
    harness.run_to_rest();

    // Assert
    assert_eq!(
        harness
            .snapshot()
            .run
            .as_ref()
            .map(krixis_core::run::Run::phase),
        Some(Phase::Closed(CloseReason::QuestionStored))
    );
    let question = harness
        .artifacts
        .json("runs/krixis-loop-test/questions/1.json");
    assert_eq!(question["decision"], 1);
}
