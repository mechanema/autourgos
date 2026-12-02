// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The answers that a decider returns, before any policy.
//!
//! `krixis-policy` reads them, with the thresholds, to pick the band of each answer and the verdict
//! of the gate. The stored decision record, `decision_record.json` in `docs/specification.md`,
//! section 8, is the [`DecisionRecord`] of `krixis-core`. It holds the same types as this module
//! for the gate, the provider, the rubric version, the kind of each question and each answer.
//!
//! [`DecisionRecord`]: krixis_core::decision::DecisionRecord

use alloc::vec::Vec;

use krixis_core::decision::{Answer, ProviderRef, QuestionKind, RubricVersion};
use krixis_core::gate::Gate;
use serde::{Deserialize, Serialize};

use crate::cache_key::CacheKey;
use crate::rubric::{Question, QuestionId, Rubric};

/// A value outside the range of a [`Confidence`].
///
/// A score outside 1 to 5 is a [`RangeError`](krixis_core::decision::RangeError) of
/// `krixis-core`.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ValueError {
    /// The confidence is not a number from 0 to 1.
    #[error("confidence {0} is not a number from 0 to 1")]
    ConfidenceOutOfRange(f64),
}

/// The confidence of an answer: the probability, from 0 to 1, that the answer is right.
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

/// Why an answer is unreadable. Every unreadable answer falls in the low band
/// (`docs/specification.md`, section 7, "Answers").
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
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    /// A readable answer, with its confidence.
    Answered {
        /// The answer: a JSON boolean or number.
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
    /// Reads `answer` with its `confidence` for a question of `kind`: an answer of the wrong kind
    /// is unreadable.
    #[must_use]
    pub fn read(kind: QuestionKind, answer: Answer, confidence: Confidence) -> Self {
        if answer.is_kind_of(kind) {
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionRecord {
    /// The id of the question.
    pub question: QuestionId,
    /// Whether the question blocks.
    pub blocking: bool,
    /// The kind of the question, with the answer that meets it.
    #[serde(flatten)]
    pub kind: QuestionKind,
    /// What the Decision Model replied.
    pub response: Response,
}

/// What a decider returns: the answers of a Decision Model to every question of a rubric, before
/// any policy.
///
/// It is not the stored decision record, the
/// [`DecisionRecord`](krixis_core::decision::DecisionRecord) of `krixis-core`
/// (`docs/specification.md`, section 8, `decision_record.json`). `krixis-policy` builds that record
/// from these answers, and adds what the decider does not know:
///
/// - `run_id`, `seq`, `decided_at` and `prev_hash`, which the run's Durable Object passes in: this
///   crate reads no clock;
/// - the band of each answer and the `verdict`, from the thresholds.
///
/// The `rubric` field of the record, the rubric id and version, is `gate` and `rubric_version`
/// here: there is one rubric per gate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelAnswers {
    /// The decision gate.
    pub gate: Gate,
    /// The version of the rubric.
    pub rubric_version: RubricVersion,
    /// The Decision Model that answered.
    pub provider: ProviderRef,
    /// The hash of the canonical JSON of the provider, the whole rubric and the context.
    pub cache_key: CacheKey,
    /// One record per question of the rubric, in the order of the rubric.
    pub answers: Vec<QuestionRecord>,
}

impl ModelAnswers {
    /// Builds the answers to `rubric`, with the response that `respond` gives to each question.
    pub(crate) fn new(
        rubric: &Rubric,
        provider: &ProviderRef,
        cache_key: CacheKey,
        mut respond: impl FnMut(&Question) -> Response,
    ) -> Self {
        let answers = rubric
            .questions
            .iter()
            .map(|question| QuestionRecord {
                question: question.id.clone(),
                blocking: question.blocking,
                kind: question.kind,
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
    use krixis_core::decision::{Answer, MinScore, QuestionKind, Score};
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{Confidence, Response, UnreadableReason, ValueError};

    fn confidence(value: f64) -> Confidence {
        Confidence::try_from(value).expect("value should be a confidence")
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
        let predicate = QuestionKind::Predicate { expected: true };
        let score = QuestionKind::Score {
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
    fn responses_serialize_with_a_status() {
        let answered = Response::Answered {
            answer: Answer::Predicate(true),
            confidence: confidence(0.95),
        };
        let scored = Response::Answered {
            answer: Answer::Score(Score::try_from(2.6).expect("2.6 should be a score")),
            confidence: confidence(0.7),
        };

        assert_eq!(
            serde_json::to_value(answered).expect("response should serialize"),
            json!({"status": "answered", "answer": true, "confidence": 0.95})
        );
        assert_eq!(
            serde_json::to_value(scored).expect("response should serialize"),
            json!({"status": "answered", "answer": 2.6, "confidence": 0.7})
        );
        assert_eq!(
            serde_json::to_value(Response::unreadable(UnreadableReason::ScoreOutOfRange))
                .expect("response should serialize"),
            json!({"status": "unreadable", "reason": "score_out_of_range"})
        );
        for (name, json) in [
            (
                "a confidence above 1",
                json!({"status": "answered", "answer": true, "confidence": 1.2}),
            ),
            (
                "a score above 5",
                json!({"status": "answered", "answer": 7, "confidence": 0.9}),
            ),
        ] {
            assert!(
                serde_json::from_value::<Response>(json).is_err(),
                "a response with {name} should not deserialize"
            );
        }
    }
}
