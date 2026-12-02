// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Tests of the mock decider, through the `Decider` trait.

use krixis_decider::{
    Answer, CacheKey, Confidence, Context, Decider, DecisionRecord, MockDecider, Provider,
    QuestionId, Response, Rubric, Score, UnreadableReason,
};
use serde_json::json;
use similar_asserts::assert_eq;

/// The triage rubric of `docs/specification.md`, section 7, "Triage Gate", with one score question
/// added.
fn triage_rubric() -> Rubric {
    serde_json::from_value(json!({
        "gate": "triage",
        "version": 1,
        "questions": [
            {"id": "TRIAGE-01", "text": "Is the intent a security change?",
             "kind": "predicate", "expected": false, "blocking": false},
            {"id": "TRIAGE-02", "text": "Is the change small enough for the light track?",
             "kind": "predicate", "expected": true, "blocking": false},
            {"id": "TRIAGE-03",
             "text": "Is the intent clear enough to plan without asking the requester?",
             "kind": "predicate", "expected": true, "blocking": true},
            {"id": "TRIAGE-04", "text": "How precise is the intent?",
             "kind": "score", "min_score": 3, "blocking": false}
        ]
    }))
    .expect("triage rubric should deserialize")
}

fn context() -> Context {
    Context::new().with_section("intent", "Add a --verbose flag to the command-line tool.")
}

fn id(text: &str) -> QuestionId {
    QuestionId::try_from(text).expect("text should be a question id")
}

fn confidence(value: f64) -> Confidence {
    Confidence::try_from(value).expect("value should be a confidence")
}

fn score(value: f64) -> Answer {
    Answer::Score(Score::try_from(value).expect("value should be a score"))
}

/// Runs any decider, as the run's Durable Object and the local runner do.
fn decide(decider: &impl Decider, rubric: &Rubric) -> DecisionRecord {
    pollster::block_on(decider.decide(rubric, &context())).expect("decision should succeed")
}

fn responses(record: &DecisionRecord) -> Vec<(&str, Response)> {
    record
        .answers
        .iter()
        .map(|answer| (answer.question.as_str(), answer.response))
        .collect()
}

#[test]
fn a_meeting_mock_meets_every_question_at_its_confidence() {
    let decider = MockDecider::meeting(confidence(0.95));
    let rubric = triage_rubric();

    let record = decide(&decider, &rubric);

    let answered = |answer| Response::Answered {
        answer,
        confidence: confidence(0.95),
    };
    assert_eq!(
        responses(&record),
        [
            ("TRIAGE-01", answered(Answer::Predicate(false))),
            ("TRIAGE-02", answered(Answer::Predicate(true))),
            ("TRIAGE-03", answered(Answer::Predicate(true))),
            ("TRIAGE-04", answered(score(3.0))),
        ]
    );
    assert_eq!(record.gate, rubric.gate);
    assert_eq!(record.rubric_version, rubric.version);
    assert_eq!(record.provider, Provider::new("mock", "mock", "1"));
    assert_eq!(
        record.cache_key,
        CacheKey::compute(decider.provider(), &rubric, &context())
            .expect("cache key should compute")
    );
}

#[test]
fn a_silent_mock_leaves_every_question_without_an_answer() {
    let record = decide(&MockDecider::silent(), &triage_rubric());

    assert!(
        record
            .answers
            .iter()
            .all(|answer| answer.response == Response::unreadable(UnreadableReason::Missing)),
        "every answer should be missing: {record:?}"
    );
}

// Example T-9 of the specification: `TRIAGE-03` refused. A scripted score for a predicate is of the
// wrong kind, and a question that the rubric does not have is ignored.
#[test]
fn scripted_responses_follow_the_rules_of_unreadable_answers() {
    let decider = MockDecider::silent()
        .with_answer(id("TRIAGE-01"), Answer::Predicate(false), confidence(0.97))
        .with_answer(id("TRIAGE-02"), score(4.0), confidence(0.93))
        .with_unreadable(id("TRIAGE-03"), UnreadableReason::Refused)
        .with_answer(id("TRIAGE-04"), score(2.5), confidence(0.70))
        .with_answer(id("PLAN-01"), Answer::Predicate(true), confidence(0.99));

    let record = decide(&decider, &triage_rubric());

    assert_eq!(
        responses(&record),
        [
            (
                "TRIAGE-01",
                Response::Answered {
                    answer: Answer::Predicate(false),
                    confidence: confidence(0.97)
                }
            ),
            (
                "TRIAGE-02",
                Response::unreadable(UnreadableReason::WrongKind)
            ),
            ("TRIAGE-03", Response::unreadable(UnreadableReason::Refused)),
            (
                "TRIAGE-04",
                Response::Answered {
                    answer: score(2.5),
                    confidence: confidence(0.70)
                }
            ),
        ]
    );
}

#[test]
fn the_provider_goes_into_the_record_and_the_cache_key() {
    let rubric = triage_rubric();
    let default = decide(&MockDecider::silent(), &rubric);
    let provider = Provider::new("mock", "mock", "2");

    let record = decide(
        &MockDecider::silent().with_provider(provider.clone()),
        &rubric,
    );

    assert_eq!(record.provider, provider);
    assert_ne!(
        record.cache_key, default.cache_key,
        "a new model version should change the cache key"
    );
}

#[test]
fn the_record_serializes_with_the_fields_of_the_specification() {
    let rubric: Rubric = serde_json::from_value(json!({
        "gate": "tool_watchdog",
        "version": 1,
        "questions": [{
            "id": "WATCH-01", "text": "Is the command safe to run in the sandbox?",
            "kind": "predicate", "expected": true, "blocking": true
        }]
    }))
    .expect("rubric should deserialize");
    let record = decide(&MockDecider::meeting(confidence(0.95)), &rubric);

    let value = serde_json::to_value(&record).expect("record should serialize");

    assert_eq!(
        value,
        json!({
            "gate": "tool_watchdog",
            "rubric_version": 1,
            "provider": {"name": "mock", "model": "mock", "model_version": "1"},
            "cache_key": record.cache_key.as_str(),
            "answers": [{
                "question": "WATCH-01",
                "blocking": true,
                "kind": "predicate",
                "expected": true,
                "response": {
                    "status": "answered",
                    "answer": {"kind": "predicate", "value": true},
                    "confidence": 0.95
                }
            }]
        })
    );
    assert_eq!(
        serde_json::from_value::<DecisionRecord>(value).expect("record should deserialize"),
        record
    );
}
