// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The stored decision record, `decision_record.json` of section 8, built from a decision and what
//! the run's Durable Object passes in.

use krixis_core::decision::{
    Answer, AnswerRecord, Band, DecisionRecord, PrReviewVerdict, QuestionKind, RubricRef,
    RubricVersion, Score, Verdict,
};
use krixis_core::gate::{Gate, PrReviewOutcome};
use krixis_core::id::RunId;
use krixis_core::units::Timestamp;
use krixis_policy::{Thresholds, pr_review, rubric_id};
use similar_asserts::assert_eq;

use super::harness::{answers, cache_key, no, pr_review_rubric, provider, refused, score, yes};

fn record() -> DecisionRecord {
    let rubric = pr_review_rubric();
    let answers = answers(
        &rubric,
        &[
            ("REVIEW-01", yes(0.95)),
            ("SEC-01", no(0.98)),
            ("FIX-01", yes(0.60)),
            ("QUAL-01", refused()),
        ],
    );
    pr_review(&rubric, Thresholds::default(), &answers, false).into_record(
        RunId::new("krixis-record").expect("the run id should be valid"),
        7,
        answers.cache_key.clone(),
        answers.provider.clone(),
        Timestamp(42_000),
    )
}

#[test]
fn the_record_holds_what_the_durable_object_passes_in() {
    let record = record();

    assert_eq!(record.run_id.as_str(), "krixis-record");
    assert_eq!(record.seq, 7);
    assert_eq!(record.cache_key, String::from(cache_key()));
    assert_eq!(record.provider, provider());
    assert_eq!(record.decided_at, Timestamp(42_000));
    assert_eq!(record.prev_hash, None);
}

#[test]
fn the_record_holds_the_rubric_the_answers_and_the_verdict() {
    let record = record();

    assert_eq!(
        record.rubric,
        RubricRef {
            id: "pr_review".to_owned(),
            version: RubricVersion::try_from(1).expect("1 should be a rubric version"),
        }
    );
    assert_eq!(record.gate(), Gate::PrReview);
    assert_eq!(
        record.verdict,
        Verdict::PrReview(PrReviewVerdict {
            outcome: PrReviewOutcome::Draft,
            highlighted: vec![],
            unchecked: vec!["QUAL-01".to_owned()],
        })
    );
    assert_eq!(
        record.answers.first(),
        Some(&AnswerRecord {
            id: "REVIEW-01".to_owned(),
            kind: QuestionKind::Predicate { expected: true },
            blocking: true,
            answer: Some(Answer::Predicate(true)),
            confidence: Some(0.95),
            band: Band::Confident,
        })
    );
    assert_eq!(
        record
            .answers
            .iter()
            .map(|answer| (answer.id.as_str(), answer.band))
            .collect::<Vec<_>>(),
        vec![
            ("REVIEW-01", Band::Confident),
            ("SEC-01", Band::Confident),
            ("FIX-01", Band::Uncertain),
            ("QUAL-01", Band::Low),
        ]
    );
}

#[test]
fn the_record_round_trips_through_json() {
    let record = record();

    let json = serde_json::to_value(&record).expect("a decision record should serialize");
    let back: DecisionRecord =
        serde_json::from_value(json.clone()).expect("a decision record should deserialize");

    assert_eq!(back, record);
    assert_eq!(json["gate"], "pr_review");
    assert_eq!(json["rubric"]["id"], "pr_review");
    assert_eq!(json["verdict"]["outcome"], "draft");
    assert_eq!(json["answers"][3]["band"], "low");
    assert!(
        json["answers"][3]["answer"].is_null(),
        "a refused answer should be recorded as null"
    );
}

#[test]
fn the_rubric_id_follows_the_gate_field_of_the_rubric() {
    for gate in [Gate::Triage, Gate::Plan, Gate::ToolWatchdog, Gate::PrReview] {
        assert_eq!(
            serde_json::to_value(gate).expect("a gate should serialize"),
            rubric_id(gate),
            "the rubric id of {gate:?} should be the gate field of its rubric"
        );
    }
}

#[test]
fn a_score_answer_keeps_its_fraction() {
    let rubric = pr_review_rubric();
    let answers = answers(&rubric, &[("QUAL-01", score(2.6, 0.95))]);

    let decision = pr_review(&rubric, Thresholds::default(), &answers, false);

    assert_eq!(
        decision.answers().get(3).and_then(|record| record.answer),
        Some(Answer::Score(
            Score::try_from(2.6).expect("2.6 should be a score")
        ))
    );
}
