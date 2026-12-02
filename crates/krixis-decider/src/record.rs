// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The decision record that a decider returns (`docs/specification.md`, section 8,
//! `decision_record.json`).
//!
//! Provisional: these types move to `krixis-core` once #40 merges.

use alloc::string::String;
use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::cache_key::CacheKey;
use crate::rubric::{Expectation, Gate, Question, QuestionId, Rubric, RubricVersion};

/// A value outside the range of a [`Score`] or a [`Confidence`].
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ValueError {
    /// The score is not a number from 1 to 5.
    #[error("score {0} is not a number from 1 to 5")]
    ScoreOutOfRange(f64),
    /// The confidence is not a number from 0 to 1.
    #[error("confidence {0} is not a number from 0 to 1")]
    ConfidenceOutOfRange(f64),
}

/// The Decision Model that answers: provider, model name and model version.
///
/// The three fields go into the [`CacheKey`], and thresholds are calibrated per provider, model and
/// rubric version.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Provider {
    /// The provider, such as `mock`.
    pub name: String,
    /// The model name.
    pub model: String,
    /// The model version.
    pub model_version: String,
}

impl Provider {
    /// Creates a provider from its name, its model name and its model version.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        model: impl Into<String>,
        model_version: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            model: model.into(),
            model_version: model_version.into(),
        }
    }
}

/// A score answer: a number from 1 to 5. Fractions are allowed.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Score(f64);

impl Score {
    /// Returns the score as a number.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Score {
    type Error = ValueError;

    fn try_from(score: f64) -> Result<Self, Self::Error> {
        if (1.0..=5.0).contains(&score) {
            Ok(Self(score))
        } else {
            Err(ValueError::ScoreOutOfRange(score))
        }
    }
}

impl From<Score> for f64 {
    fn from(score: Score) -> Self {
        score.0
    }
}

/// The confidence of an answer: the probability, from 0 to 1, that the answer is right.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Confidence(f64);

impl Confidence {
    /// Returns the confidence as a number.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Confidence {
    type Error = ValueError;

    fn try_from(confidence: f64) -> Result<Self, Self::Error> {
        if (0.0..=1.0).contains(&confidence) {
            Ok(Self(confidence))
        } else {
            Err(ValueError::ConfidenceOutOfRange(confidence))
        }
    }
}

impl From<Confidence> for f64 {
    fn from(confidence: Confidence) -> Self {
        confidence.0
    }
}

/// A readable answer.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Answer {
    /// The answer to a predicate.
    Predicate(bool),
    /// The answer to a score question.
    Score(Score),
}

impl Answer {
    /// Returns the answer that meets `expectation`: the expected answer of a predicate, the minimum
    /// score of a score question.
    #[must_use]
    pub fn meeting(expectation: Expectation) -> Self {
        match expectation {
            Expectation::Predicate { expected } => Self::Predicate(expected),
            Expectation::Score { min_score } => Self::Score(Score(f64::from(min_score.get()))),
        }
    }

    const fn is_kind_of(self, expectation: Expectation) -> bool {
        matches!(
            (self, expectation),
            (Self::Predicate(_), Expectation::Predicate { .. })
                | (Self::Score(_), Expectation::Score { .. })
        )
    }
}

/// Why an answer is unreadable. Every unreadable answer falls in the low band
/// (`docs/specification.md`, section 7, "Answers").
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreadableReason {
    /// The reply has no answer to the question.
    Missing,
    /// The model refused to answer.
    Refused,
    /// The reply has two answers or more to the question.
    Duplicated,
    /// The answer is of the wrong kind, such as a score for a predicate.
    WrongKind,
    /// The score is outside 1 to 5.
    ScoreOutOfRange,
    /// The confidence is missing, not a number, or outside 0 to 1.
    InvalidConfidence,
}

/// What the Decision Model replied to one question.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    /// A readable answer, with its confidence.
    Answered {
        /// The answer.
        answer: Answer,
        /// The confidence of the answer.
        confidence: Confidence,
    },
    /// An unreadable answer.
    Unreadable {
        /// Why the answer is unreadable.
        reason: UnreadableReason,
    },
}

impl Response {
    /// Reads `answer` with its `confidence` for a question of `expectation`: an answer of the wrong
    /// kind is unreadable.
    #[must_use]
    pub fn read(expectation: Expectation, answer: Answer, confidence: Confidence) -> Self {
        if answer.is_kind_of(expectation) {
            Self::Answered { answer, confidence }
        } else {
            Self::unreadable(UnreadableReason::WrongKind)
        }
    }

    /// Returns an unreadable response.
    #[must_use]
    pub const fn unreadable(reason: UnreadableReason) -> Self {
        Self::Unreadable { reason }
    }
}

/// The record of one question: its id, whether it blocks, the answer that meets it, and the
/// response.
///
/// `krixis-policy` adds the band of the response, from the thresholds of the provider, the model
/// and the rubric version.
///
/// Provisional: moves to `krixis-core` once #40 merges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionRecord {
    /// The id of the question.
    pub question: QuestionId,
    /// Whether the question blocks.
    pub blocking: bool,
    /// The kind of the question, with the answer that meets it.
    #[serde(flatten)]
    pub expected: Expectation,
    /// What the Decision Model replied.
    pub response: Response,
}

/// What a decider returns: the answers of a Decision Model to every question of a rubric.
///
/// Provisional: moves to `krixis-core` once #40 merges, where it becomes the `decision_record.json`
/// artifact of `docs/specification.md`, section 8. The decider fills the fields it knows. The
/// others are added outside the decider:
///
/// - `run_id`, `seq`, `decided_at` and `prev_hash` by the run's Durable Object, which passes in the
///   time and the identifiers: this crate reads no clock;
/// - the band of each answer and the `verdict` by `krixis-policy`, from the thresholds.
///
/// The `rubric` field of the specification, the rubric id and version, is `gate` and
/// `rubric_version` here: there is one rubric per gate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionRecord {
    /// The decision gate.
    pub gate: Gate,
    /// The version of the rubric.
    pub rubric_version: RubricVersion,
    /// The Decision Model that answered.
    pub provider: Provider,
    /// The hash of the canonical JSON of the provider, the whole rubric and the context.
    pub cache_key: CacheKey,
    /// One record per question of the rubric, in the order of the rubric.
    pub answers: Vec<QuestionRecord>,
}

impl DecisionRecord {
    /// Builds the record of `rubric`, with the response that `respond` gives to each question.
    pub(crate) fn new(
        rubric: &Rubric,
        provider: &Provider,
        cache_key: CacheKey,
        mut respond: impl FnMut(&Question) -> Response,
    ) -> Self {
        let answers = rubric
            .questions
            .iter()
            .map(|question| QuestionRecord {
                question: question.id.clone(),
                blocking: question.blocking,
                expected: question.expectation,
                response: respond(question),
            })
            .collect();
        Self {
            gate: rubric.gate,
            rubric_version: rubric.version,
            provider: provider.clone(),
            cache_key,
            answers,
        }
    }

    /// Returns the response to the question `id`, if the rubric has it.
    #[must_use]
    pub fn response(&self, id: &QuestionId) -> Option<&Response> {
        self.answers
            .iter()
            .find(|record| &record.question == id)
            .map(|record| &record.response)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{Answer, Confidence, Response, Score, UnreadableReason, ValueError};
    use crate::rubric::{Expectation, MinScore};

    fn confidence(value: f64) -> Confidence {
        Confidence::try_from(value).expect("value should be a confidence")
    }

    #[test]
    fn scores_are_numbers_from_one_to_five_with_fractions() {
        for value in [1.0, 2.6, 5.0] {
            assert_eq!(Score::try_from(value).map(Score::get), Ok(value));
        }
        for value in [0.99, 5.01, f64::NAN, f64::INFINITY] {
            assert!(
                Score::try_from(value).is_err(),
                "{value} should not be a score"
            );
        }
    }

    #[test]
    fn confidences_are_numbers_from_zero_to_one() {
        for value in [0.0, 0.45, 1.0] {
            assert_eq!(Confidence::try_from(value).map(Confidence::get), Ok(value));
        }
        assert_eq!(
            Confidence::try_from(1.5),
            Err(ValueError::ConfidenceOutOfRange(1.5))
        );
        for value in [-0.1, f64::NAN, f64::NEG_INFINITY] {
            assert!(
                Confidence::try_from(value).is_err(),
                "{value} should not be a confidence"
            );
        }
    }

    #[test]
    fn an_answer_of_the_wrong_kind_is_unreadable() {
        let predicate = Expectation::Predicate { expected: true };
        let score = Expectation::Score {
            min_score: MinScore::try_from(3).expect("3 should be a minimum score"),
        };
        let four = Answer::Score(Score::try_from(4.0).expect("4 should be a score"));

        assert_eq!(
            Response::read(predicate, Answer::Predicate(false), confidence(0.9)),
            Response::Answered {
                answer: Answer::Predicate(false),
                confidence: confidence(0.9)
            }
        );
        assert_eq!(
            Response::read(predicate, four, confidence(0.9)),
            Response::unreadable(UnreadableReason::WrongKind)
        );
        assert_eq!(
            Response::read(score, Answer::Predicate(true), confidence(0.9)),
            Response::unreadable(UnreadableReason::WrongKind)
        );
    }

    #[test]
    fn the_meeting_answer_is_the_expected_answer_or_the_minimum_score() {
        let min_score = MinScore::try_from(3).expect("3 should be a minimum score");

        assert_eq!(
            Answer::meeting(Expectation::Predicate { expected: false }),
            Answer::Predicate(false)
        );
        assert_eq!(
            Answer::meeting(Expectation::Score { min_score }),
            Answer::Score(Score::try_from(3.0).expect("3 should be a score"))
        );
    }

    #[test]
    fn responses_serialize_with_a_status() {
        let answered = Response::Answered {
            answer: Answer::Predicate(true),
            confidence: confidence(0.95),
        };

        assert_eq!(
            serde_json::to_value(answered).expect("response should serialize"),
            json!({
                "status": "answered",
                "answer": {"kind": "predicate", "value": true},
                "confidence": 0.95
            })
        );
        assert_eq!(
            serde_json::to_value(Response::unreadable(UnreadableReason::ScoreOutOfRange))
                .expect("response should serialize"),
            json!({"status": "unreadable", "reason": "score_out_of_range"})
        );
        assert!(
            serde_json::from_value::<Response>(
                json!({"status": "answered", "answer": {"kind": "predicate",
                "value": true}, "confidence": 1.2})
            )
            .is_err(),
            "a confidence above 1 should not deserialize"
        );
    }
}
