// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! How a gate reads the answer to one question: section 7 of the specification, "Answers".

use alloc::borrow::ToOwned as _;

use krixis_core::decision::{Answer, AnswerRecord, Band, QuestionKind, Score};
use krixis_decider::{ModelAnswers, Question, Response};

use crate::thresholds::Thresholds;

/// Whether a readable answer meets its question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meeting {
    /// A predicate answer equals the expected answer, or a score is at or above the minimum score.
    Meets,
    /// The answer does not meet its question.
    DoesNotMeet,
}

/// What a decision table reads of one answer: its band, and whether it meets its question.
///
/// In the low band, whether the answer meets its question does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    /// The confidence is at or above `high`.
    Confident(Meeting),
    /// The confidence is at or above `low`, and below `high`.
    Uncertain(Meeting),
    /// The confidence is below `low`, or the answer is unreadable.
    Low,
}

impl Reading {
    /// The band of the reading, for the decision record.
    pub(crate) const fn band(self) -> Band {
        match self {
            Self::Confident(Meeting::Meets | Meeting::DoesNotMeet) => Band::Confident,
            Self::Uncertain(Meeting::Meets | Meeting::DoesNotMeet) => Band::Uncertain,
            Self::Low => Band::Low,
        }
    }
}

/// Reads the answer to `question` in `answers`, and returns its record with the reading that its
/// vote comes from, so that the two cannot disagree.
///
/// The question of the rubric decides the kind and the blocking value. The answer is unreadable,
/// and in the low band, when `answers` holds no record of the question, two records or more, a
/// [`Response::Unreadable`], or an answer of the wrong kind.
pub(crate) fn read(
    question: &Question,
    answers: &ModelAnswers,
    thresholds: Thresholds,
) -> (AnswerRecord, Reading) {
    let mut records = answers
        .answers
        .iter()
        .filter(|record| record.question == question.id);
    let response = match (records.next(), records.next()) {
        (Some(record), None) => Some(record.response),
        // No answer, or two answers or more to one question.
        (None, None | Some(_)) | (Some(_), Some(_)) => None,
    };
    let readable = response.and_then(|response| match response {
        Response::Answered { answer, confidence } => {
            meeting(question.kind, answer).map(|meeting| (answer, confidence, meeting))
        }
        Response::Unreadable { .. } => None,
    });
    let (answer, confidence, reading) = match readable {
        Some((answer, confidence, meeting)) => {
            let reading = match thresholds.band(confidence) {
                Band::Confident => Reading::Confident(meeting),
                Band::Uncertain => Reading::Uncertain(meeting),
                Band::Low => Reading::Low,
            };
            (Some(answer), Some(confidence.get()), reading)
        }
        None => (None, None, Reading::Low),
    };
    let record = AnswerRecord {
        id: question.id.as_str().to_owned(),
        kind: question.kind,
        blocking: question.blocking,
        answer,
        confidence,
        band: reading.band(),
    };
    (record, reading)
}

/// Whether `answer` meets a question of `kind`, or `None` when the answer is of the wrong kind.
fn meeting(kind: QuestionKind, answer: Answer) -> Option<Meeting> {
    let meets = match (kind, answer) {
        (QuestionKind::Predicate { expected }, Answer::Predicate(value)) => value == expected,
        (QuestionKind::Score { min_score }, Answer::Score(score)) => {
            score >= Score::from(min_score)
        }
        (QuestionKind::Predicate { .. }, Answer::Score(_))
        | (QuestionKind::Score { .. }, Answer::Predicate(_)) => return None,
    };
    Some(if meets {
        Meeting::Meets
    } else {
        Meeting::DoesNotMeet
    })
}

#[cfg(test)]
mod tests {
    use krixis_core::decision::{
        Answer, Band, MinScore, ProviderRef, QuestionKind, RubricVersion, Score,
    };
    use krixis_core::gate::Gate;
    use krixis_decider::{
        CacheKey, Confidence, ModelAnswers, Question, QuestionId, QuestionRecord, Response,
        UnreadableReason,
    };
    use similar_asserts::assert_eq;

    use super::{Meeting, Reading, read};
    use crate::thresholds::Thresholds;

    fn question(kind: QuestionKind) -> Question {
        Question {
            id: QuestionId::try_from("QUAL-01").expect("the id should be valid"),
            text: "Is the patch easy to review?".to_owned(),
            kind,
            blocking: false,
        }
    }

    fn score_question(min_score: u8) -> Question {
        question(QuestionKind::Score {
            min_score: MinScore::try_from(min_score).expect("the value should be a minimum score"),
        })
    }

    fn answered(answer: Answer, confidence: f64) -> Response {
        Response::Answered {
            answer,
            confidence: Confidence::try_from(confidence).expect("the value should be a confidence"),
        }
    }

    fn score(value: f64) -> Answer {
        Answer::Score(Score::try_from(value).expect("the value should be a score"))
    }

    fn answers(question: &Question, responses: &[Response]) -> ModelAnswers {
        ModelAnswers {
            gate: Gate::PrReview,
            rubric_version: RubricVersion::try_from(1).expect("1 should be a rubric version"),
            provider: ProviderRef::new("mock", "mock", "1"),
            cache_key: CacheKey::try_from("0".repeat(64)).expect("the key should be valid"),
            answers: responses
                .iter()
                .map(|response| QuestionRecord {
                    question: question.id.clone(),
                    blocking: question.blocking,
                    kind: question.kind,
                    response: *response,
                })
                .collect(),
        }
    }

    fn reading(question: &Question, responses: &[Response]) -> Reading {
        read(
            question,
            &answers(question, responses),
            Thresholds::default(),
        )
        .1
    }

    #[test]
    fn a_score_meets_its_question_at_or_above_the_minimum_score() {
        let question = score_question(3);

        assert_eq!(
            reading(&question, &[answered(score(3.0), 0.95)]),
            Reading::Confident(Meeting::Meets)
        );
        assert_eq!(
            reading(&question, &[answered(score(2.6), 0.95)]),
            Reading::Confident(Meeting::DoesNotMeet)
        );
        assert_eq!(
            reading(&question, &[answered(score(2.5), 0.70)]),
            Reading::Uncertain(Meeting::DoesNotMeet)
        );
    }

    #[test]
    fn a_predicate_meets_its_question_when_it_equals_the_expected_answer() {
        let question = question(QuestionKind::Predicate { expected: false });

        assert_eq!(
            reading(&question, &[answered(Answer::Predicate(false), 0.97)]),
            Reading::Confident(Meeting::Meets)
        );
        assert_eq!(
            reading(&question, &[answered(Answer::Predicate(true), 0.80)]),
            Reading::Uncertain(Meeting::DoesNotMeet)
        );
    }

    #[test]
    fn unreadable_answers_fall_in_the_low_band() {
        let question = score_question(3);
        let readable = answered(score(4.0), 0.95);

        for (name, responses) in [
            ("no answer", vec![]),
            (
                "a refusal",
                vec![Response::unreadable(UnreadableReason::Refused)],
            ),
            ("two answers", vec![readable, readable]),
            (
                "an answer of the wrong kind",
                vec![answered(Answer::Predicate(true), 0.95)],
            ),
        ] {
            let (record, reading) = read(
                &question,
                &answers(&question, &responses),
                Thresholds::default(),
            );

            assert_eq!(reading, Reading::Low, "{name} should be in the low band");
            assert_eq!(record.band, Band::Low, "{name} should be recorded as low");
            assert_eq!(record.answer, None, "{name} should record no answer");
            assert_eq!(
                record.confidence, None,
                "{name} should record no confidence"
            );
        }
    }

    #[test]
    fn a_readable_answer_below_low_keeps_its_answer_and_confidence() {
        let question = score_question(3);

        let (record, reading) = read(
            &question,
            &answers(&question, &[answered(score(4.0), 0.30)]),
            Thresholds::default(),
        );

        assert_eq!(reading, Reading::Low);
        assert_eq!(record.band, Band::Low);
        assert_eq!(record.answer, Some(score(4.0)));
        assert_eq!(record.confidence, Some(0.30));
        assert_eq!(record.id, "QUAL-01");
        assert_eq!(record.kind, question.kind);
        assert!(
            !record.blocking,
            "the record should keep the blocking value"
        );
    }
}
