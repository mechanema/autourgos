// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The rubric of a decision gate, as the build compiles it to JSON (`docs/specification.md`,
//! section 7, "Rubrics").
//!
//! Provisional: these types move to `krixis-core` with [`DecisionRecord`](crate::DecisionRecord)
//! once #40 merges. The build validates a rubric as a whole: unique ids, the questions each gate
//! needs, the pass mark (#21). These types only check what each field holds on its own.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::num::NonZeroU32;

use serde::{Deserialize, Serialize};

/// An error in one field of a rubric.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RubricError {
    /// The question id is not upper-case letters, a hyphen and two digits.
    #[error("question id {0:?} is not upper-case letters, a hyphen and two digits")]
    InvalidQuestionId(String),
    /// The rubric version is zero.
    #[error("the rubric version must be a positive integer")]
    ZeroVersion,
    /// The minimum score is outside 1 to 5.
    #[error("minimum score {0} is outside 1 to 5")]
    MinScoreOutOfRange(u8),
}

/// The decision gate that a rubric serves.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// When a run starts or resumes.
    Triage,
    /// After the Architect writes a plan.
    Plan,
    /// At each command that the allowlist marks for review.
    ToolWatchdog,
    /// After the hard gates and the Critic.
    PrReview,
}

/// The version of a rubric: a positive integer, raised on every change to a question.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RubricVersion(NonZeroU32);

impl RubricVersion {
    /// Returns the version as an integer.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl TryFrom<u32> for RubricVersion {
    type Error = RubricError;

    fn try_from(version: u32) -> Result<Self, Self::Error> {
        NonZeroU32::new(version)
            .map(Self)
            .ok_or(RubricError::ZeroVersion)
    }
}

impl fmt::Display for RubricVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The id of a question: upper-case letters, a hyphen and two digits, such as `PLAN-01`.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct QuestionId(String);

impl QuestionId {
    /// Returns the id as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn is_valid(id: &str) -> bool {
        let Some((prefix, number)) = id.split_once('-') else {
            return false;
        };
        !prefix.is_empty()
            && prefix.bytes().all(|byte| byte.is_ascii_uppercase())
            && number.len() == 2
            && number.bytes().all(|byte| byte.is_ascii_digit())
    }
}

impl TryFrom<String> for QuestionId {
    type Error = RubricError;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        if Self::is_valid(&id) {
            Ok(Self(id))
        } else {
            Err(RubricError::InvalidQuestionId(id))
        }
    }
}

impl TryFrom<&str> for QuestionId {
    type Error = RubricError;

    fn try_from(id: &str) -> Result<Self, Self::Error> {
        Self::try_from(String::from(id))
    }
}

impl From<QuestionId> for String {
    fn from(id: QuestionId) -> Self {
        id.0
    }
}

impl fmt::Display for QuestionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The lowest score that meets a score question: an integer from 1 to 5.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct MinScore(u8);

impl MinScore {
    /// Returns the minimum score as an integer.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for MinScore {
    type Error = RubricError;

    fn try_from(score: u8) -> Result<Self, Self::Error> {
        if (1..=5).contains(&score) {
            Ok(Self(score))
        } else {
            Err(RubricError::MinScoreOutOfRange(score))
        }
    }
}

impl From<MinScore> for u8 {
    fn from(score: MinScore) -> Self {
        score.0
    }
}

/// The kind of a question, with the answer that meets it.
///
/// It serializes as the `kind` field, with `expected` for a predicate and `min_score` for a score.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Expectation {
    /// Answered `true` or `false`.
    Predicate {
        /// The answer that meets the question.
        expected: bool,
    },
    /// Answered with a number from 1 to 5.
    Score {
        /// The lowest score that meets the question.
        min_score: MinScore,
    },
}

/// One question of a rubric.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// The id of the question, unique in the rubric.
    pub id: QuestionId,
    /// The question that the Decision Model answers.
    pub text: String,
    /// The kind of the question, with the answer that meets it.
    #[serde(flatten)]
    pub expectation: Expectation,
    /// Whether the question follows the blocking rows of its gate's decision table.
    pub blocking: bool,
}

/// The versioned list of questions of one decision gate.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rubric {
    /// The gate that every question of the rubric belongs to.
    pub gate: Gate,
    /// The version of the rubric. Thresholds are calibrated per version.
    pub version: RubricVersion,
    /// Plan rubric only: the percent of questions met that passes the gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass_mark: Option<u8>,
    /// The questions, in the order the decider asks them.
    pub questions: Vec<Question>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{Expectation, Gate, MinScore, QuestionId, Rubric, RubricError, RubricVersion};

    #[test]
    fn reads_a_compiled_rubric() {
        let compiled = json!({
            "gate": "plan",
            "version": 3,
            "pass_mark": 85,
            "questions": [
                {"id": "PLAN-01", "text": "Does the plan do what the intent asks?",
                 "kind": "predicate", "expected": true, "blocking": true},
                {"id": "PLAN-13", "text": "Is the plan easy to review?", "kind": "score",
                 "min_score": 3, "blocking": false}
            ]
        });

        let rubric: Rubric =
            serde_json::from_value(compiled.clone()).expect("rubric should deserialize");

        assert_eq!(rubric.gate, Gate::Plan);
        assert_eq!(rubric.version.get(), 3);
        assert_eq!(rubric.pass_mark, Some(85));
        assert_eq!(
            rubric.questions[0].expectation,
            Expectation::Predicate { expected: true }
        );
        assert_eq!(
            rubric.questions[1].expectation,
            Expectation::Score {
                min_score: MinScore::try_from(3).expect("3 should be a minimum score")
            }
        );
        assert_eq!(
            serde_json::to_value(&rubric).expect("rubric should serialize"),
            compiled,
            "a rubric should serialize back to its compiled JSON"
        );
    }

    #[test]
    fn gate_names_follow_the_specification() {
        let names = [Gate::Triage, Gate::Plan, Gate::ToolWatchdog, Gate::PrReview]
            .map(|gate| serde_json::to_value(gate).expect("gate should serialize"));

        assert_eq!(
            names,
            [
                json!("triage"),
                json!("plan"),
                json!("tool_watchdog"),
                json!("pr_review")
            ]
        );
    }

    #[test]
    fn accepts_question_ids_of_the_specification() {
        for id in ["TRIAGE-01", "PLAN-20", "SEC-01", "WATCH-01", "A-00"] {
            assert!(
                QuestionId::try_from(id).is_ok(),
                "{id} should be a question id"
            );
        }
    }

    #[test]
    fn rejects_malformed_question_ids() {
        for id in [
            "",
            "PLAN",
            "PLAN-1",
            "PLAN-001",
            "plan-01",
            "-01",
            "PLAN-0A",
            "PL4N-01",
            "PLAN_01",
            "SCOPE-02-1",
        ] {
            assert_eq!(
                QuestionId::try_from(id),
                Err(RubricError::InvalidQuestionId(id.into())),
                "{id:?} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_a_zero_version_and_a_minimum_score_outside_one_to_five() {
        assert_eq!(RubricVersion::try_from(0), Err(RubricError::ZeroVersion));
        assert_eq!(
            MinScore::try_from(0),
            Err(RubricError::MinScoreOutOfRange(0))
        );
        assert_eq!(
            MinScore::try_from(6),
            Err(RubricError::MinScoreOutOfRange(6))
        );
        assert!(
            serde_json::from_value::<Rubric>(
                json!({"gate": "triage", "version": 0, "questions": []})
            )
            .is_err(),
            "a rubric of version 0 should not deserialize"
        );
    }
}
