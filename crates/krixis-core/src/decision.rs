// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The decision record: the stored result of a decision gate, `decision_record.json` in section 8
//! of the specification.
//!
//! `krixis-decider` returns the answers of a Decision Model, `krixis-policy` turns them into a
//! [`Verdict`], and the run's Durable Object passes the record to the run state machine with
//! [`Event::DecisionMade`].
//!
//! The record serializes with the fields of section 8. The `gate` field names the gate, and the
//! shape of the `verdict` field follows it, so a record cannot hold the verdict of another gate:
//!
//! ```json
//! { "gate": "triage", "verdict": { "outcome": "clarify", "security_mark": true } }
//! { "gate": "plan", "verdict": "revise" }
//! ```
//!
//! [`Event::DecisionMade`]: crate::run::Event::DecisionMade

use serde::{Deserialize, Serialize};

use crate::gate::{Gate, PlanOutcome, PrReviewOutcome, TriageOutcome, WatchdogOutcome};
use crate::id::RunId;
use crate::units::Timestamp;

/// The stored result of a decision gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionRecord {
    /// The run identifier.
    pub run_id: RunId,
    /// The position of the record in the run.
    pub seq: u64,
    /// The rubric that the Decision Model answered.
    pub rubric: RubricRef,
    /// The Decision Model that answered.
    pub provider: ProviderRef,
    /// The hash of the canonical JSON of the rubric, the provider, the model and the context.
    pub cache_key: String,
    /// The answer to each question of the rubric.
    pub answers: Vec<AnswerRecord>,
    /// The gate and its verdict, serialized as the `gate` and `verdict` fields.
    #[serde(flatten)]
    pub verdict: Verdict,
    /// The hash of the previous record of the run, if the hash chain is chosen (issue #17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_hash: Option<String>,
    /// When the decision was made. The run's Durable Object passes the time in.
    pub decided_at: Timestamp,
}

impl DecisionRecord {
    /// The decision gate of the record.
    #[must_use]
    pub const fn gate(&self) -> Gate {
        self.verdict.gate()
    }
}

/// The rubric of a decision record: its id and its version.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RubricRef {
    /// The rubric id.
    pub id: String,
    /// The rubric version, a positive integer raised on every change to a question.
    pub version: u32,
}

/// The Decision Model of a decision record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderRef {
    /// The Decision Model provider.
    pub name: String,
    /// The model name.
    pub model: String,
    /// The model version.
    pub model_version: String,
}

/// The answer to one question of a rubric, with what the rubric expects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerRecord {
    /// The question id, such as `PLAN-01`.
    pub id: String,
    /// The kind of the question and the answer that meets it, serialized as the `kind` field and
    /// the `expected` or `min_score` field.
    #[serde(flatten)]
    pub kind: QuestionKind,
    /// Whether the question follows the blocking rows of its gate's decision table.
    pub blocking: bool,
    /// The answer, or `None` when the Decision Model gave no readable answer.
    pub answer: Option<Answer>,
    /// The confidence of the answer, from 0 to 1, or `None` when it is missing or not a number.
    pub confidence: Option<f64>,
    /// The confidence band of the answer. An unreadable answer is in the low band.
    pub band: Band,
}

/// The kind of a question, and the answer that meets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuestionKind {
    /// A question answered `true` or `false`.
    Predicate {
        /// The answer that meets the question.
        expected: bool,
    },
    /// A question answered with a score from 1 to 5.
    Score {
        /// The lowest score that meets the question, from 1 to 5.
        min_score: u8,
    },
}

/// One answer of a Decision Model. It serializes as a JSON boolean or number.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    /// The answer to a predicate.
    Predicate(bool),
    /// The answer to a score question, from 1 to 5. Fractions are allowed.
    Score(f64),
}

/// The confidence band of an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    /// The confidence is at or above the high threshold.
    Confident,
    /// The confidence is at or above the low threshold, and below the high threshold.
    Uncertain,
    /// The confidence is below the low threshold, or the answer is unreadable.
    Low,
}

/// The verdict of a decision gate: the outcome, and what the gate records next to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "gate", content = "verdict", rename_all = "snake_case")]
pub enum Verdict {
    /// The verdict of the triage gate.
    Triage(TriageVerdict),
    /// The outcome of the plan gate.
    Plan(PlanOutcome),
    /// The outcome of the tool watchdog.
    ToolWatchdog(WatchdogOutcome),
    /// The verdict of the pull request review gate.
    PrReview(PrReviewVerdict),
}

impl Verdict {
    /// The decision gate of the verdict.
    #[must_use]
    pub const fn gate(&self) -> Gate {
        match self {
            Self::Triage(_) => Gate::Triage,
            Self::Plan(_) => Gate::Plan,
            Self::ToolWatchdog(_) => Gate::ToolWatchdog,
            Self::PrReview(_) => Gate::PrReview,
        }
    }
}

/// The verdict of the triage gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TriageVerdict {
    /// The outcome of the gate.
    pub outcome: TriageOutcome,
    /// Set when `TRIAGE-01` is not confidently `false`. It caps the pull request review gate at a
    /// draft.
    pub security_mark: bool,
}

/// The verdict of the pull request review gate.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PrReviewVerdict {
    /// The outcome of the gate.
    pub outcome: PrReviewOutcome,
    /// The questions that a confident or uncertain answer does not meet. The pull request
    /// description lists them.
    #[serde(default)]
    pub highlighted: Vec<String>,
    /// The questions whose answer is in the low band. The pull request description lists them.
    #[serde(default)]
    pub unchecked: Vec<String>,
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{
        Answer, AnswerRecord, Band, DecisionRecord, PrReviewVerdict, ProviderRef, QuestionKind,
        RubricRef, TriageVerdict, Verdict,
    };
    use crate::gate::{Gate, PlanOutcome, PrReviewOutcome, TriageOutcome, WatchdogOutcome};
    use crate::id::RunId;
    use crate::units::Timestamp;

    fn record(verdict: Verdict) -> DecisionRecord {
        DecisionRecord {
            run_id: RunId::new("krixis-test").expect("the run id should be valid"),
            seq: 3,
            rubric: RubricRef {
                id: "plan".to_owned(),
                version: 1,
            },
            provider: ProviderRef {
                name: "mock".to_owned(),
                model: "mock".to_owned(),
                model_version: "1".to_owned(),
            },
            cache_key: "c0ffee".to_owned(),
            answers: vec![
                AnswerRecord {
                    id: "PLAN-01".to_owned(),
                    kind: QuestionKind::Predicate { expected: true },
                    blocking: true,
                    answer: Some(Answer::Predicate(true)),
                    confidence: Some(0.95),
                    band: Band::Confident,
                },
                AnswerRecord {
                    id: "PLAN-13".to_owned(),
                    kind: QuestionKind::Score { min_score: 3 },
                    blocking: false,
                    answer: Some(Answer::Score(2.6)),
                    confidence: Some(0.95),
                    band: Band::Confident,
                },
                AnswerRecord {
                    id: "PLAN-02".to_owned(),
                    kind: QuestionKind::Predicate { expected: true },
                    blocking: true,
                    answer: None,
                    confidence: None,
                    band: Band::Low,
                },
            ],
            verdict,
            prev_hash: None,
            decided_at: Timestamp(1_000),
        }
    }

    #[test]
    fn a_record_has_the_gate_and_verdict_fields_of_section_8() {
        let json = serde_json::to_value(record(Verdict::Plan(PlanOutcome::Revise)))
            .expect("a decision record should serialize");
        assert_eq!(json["gate"], "plan");
        assert_eq!(json["verdict"], "revise");
        assert_eq!(json["answers"][0]["kind"], "predicate");
        assert_eq!(json["answers"][0]["expected"], true);
        assert_eq!(json["answers"][1]["min_score"], 3);
        assert_eq!(json["answers"][1]["answer"], 2.6);
        assert!(
            json["answers"][2]["answer"].is_null(),
            "a missing answer should be null"
        );
        assert!(
            json.get("prev_hash").is_none(),
            "an unset prev_hash should be left out"
        );
    }

    #[test]
    fn every_verdict_round_trips_through_json() {
        let verdicts = [
            Verdict::Triage(TriageVerdict {
                outcome: TriageOutcome::Clarify,
                security_mark: true,
            }),
            Verdict::Plan(PlanOutcome::Pass),
            Verdict::ToolWatchdog(WatchdogOutcome::Deny),
            Verdict::PrReview(PrReviewVerdict {
                outcome: PrReviewOutcome::Draft,
                highlighted: vec!["QUAL-01".to_owned()],
                unchecked: vec![],
            }),
        ];
        for verdict in verdicts {
            let original = record(verdict);
            let json =
                serde_json::to_string(&original).expect("a decision record should serialize");
            let back: DecisionRecord =
                serde_json::from_str(&json).expect("a decision record should deserialize");
            assert_eq!(back, original);
        }
    }

    #[test]
    fn the_gate_comes_from_the_verdict() {
        assert_eq!(record(Verdict::Plan(PlanOutcome::Pass)).gate(), Gate::Plan);
    }

    #[test]
    fn a_verdict_of_the_wrong_shape_for_its_gate_does_not_deserialize() {
        let mut json = serde_json::to_value(record(Verdict::Plan(PlanOutcome::Pass)))
            .expect("a decision record should serialize");
        json["gate"] = "triage".into();
        let parsed: Result<DecisionRecord, _> = serde_json::from_value(json);
        assert!(
            parsed.is_err(),
            "a plan outcome should not read as a triage verdict"
        );
    }
}
