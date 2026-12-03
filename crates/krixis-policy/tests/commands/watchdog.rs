// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! A command that the allowlist marks for review runs only on a confident "safe" answer of the
//! tool watchdog: examples W-1 to W-3 of section 7, "Tool Watchdog".

use krixis_core::decision::{Answer, ProviderRef};
use krixis_core::gate::{PolicyVerdict, WatchdogOutcome};
use krixis_decider::{CacheKey, Confidence, ModelAnswers, QuestionRecord, Response, Rubric};
use krixis_policy::{Thresholds, check_command, tool_watchdog};
use similar_asserts::assert_eq;

/// The rubric of the tool watchdog: `WATCH-01`, blocking, expects `true`.
fn rubric() -> Rubric {
    serde_json::from_str(
        r#"{"gate": "tool_watchdog", "version": 1, "questions": [{
            "id": "WATCH-01", "text": "Is the command safe to run in the sandbox?",
            "kind": "predicate", "expected": true, "blocking": true
        }]}"#,
    )
    .expect("the rubric should parse")
}

/// The answer `safe` to `WATCH-01` at `confidence`.
fn answers(rubric: &Rubric, safe: bool, confidence: f64) -> ModelAnswers {
    let question = &rubric.questions[0];
    ModelAnswers {
        gate: rubric.gate,
        rubric_version: rubric.version,
        provider: ProviderRef::new("mock", "mock", "1"),
        cache_key: CacheKey::try_from("0".repeat(64)).expect("the cache key should be valid"),
        answers: vec![QuestionRecord {
            question: question.id.clone(),
            blocking: question.blocking,
            kind: question.kind,
            response: Response::Answered {
                answer: Answer::Predicate(safe),
                confidence: Confidence::try_from(confidence)
                    .expect("the confidence should be valid"),
            },
        }],
    }
}

#[test]
fn a_reviewed_command_runs_only_on_a_confident_safe_answer() {
    let verdict = check_command(&["sed", "-n", "1,20p", "README.md"]);
    assert_eq!(verdict.policy(), PolicyVerdict::Review);

    let rubric = rubric();
    for (example, safe, confidence, outcome) in [
        ("W-1", true, 0.95, WatchdogOutcome::Allow),
        ("W-2", false, 0.55, WatchdogOutcome::Deny),
        ("W-3", true, 0.89, WatchdogOutcome::Deny),
    ] {
        let decision = tool_watchdog(
            &rubric,
            Thresholds::default(),
            &answers(&rubric, safe, confidence),
        );
        assert_eq!(decision.outcome(), outcome, "example {example}");
    }
}
