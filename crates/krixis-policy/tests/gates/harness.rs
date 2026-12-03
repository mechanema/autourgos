// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The rubrics of the worked examples of section 7, and answers built as a decider returns them.

use krixis_core::decision::{Answer, MinScore, ProviderRef, QuestionKind, RubricVersion, Score};
use krixis_core::gate::Gate;
use krixis_decider::{
    CacheKey, Confidence, ModelAnswers, Question, QuestionId, QuestionRecord, Response, Rubric,
    UnreadableReason,
};

/// The question id `value`.
pub(crate) fn id(value: &str) -> QuestionId {
    QuestionId::try_from(value).expect("the question id should be valid")
}

/// A predicate question that expects `expected`.
pub(crate) fn predicate(value: &str, expected: bool, blocking: bool) -> Question {
    Question {
        id: id(value),
        text: format!("Question {value}?"),
        kind: QuestionKind::Predicate { expected },
        blocking,
    }
}

/// A score question with the minimum score `min_score`.
pub(crate) fn score_question(value: &str, min_score: u8, blocking: bool) -> Question {
    Question {
        id: id(value),
        text: format!("Question {value}?"),
        kind: QuestionKind::Score {
            min_score: MinScore::try_from(min_score).expect("the value should be a minimum score"),
        },
        blocking,
    }
}

/// A rubric of `gate` at version 1.
pub(crate) fn rubric(gate: Gate, pass_mark: Option<u8>, questions: Vec<Question>) -> Rubric {
    Rubric {
        gate,
        version: RubricVersion::try_from(1).expect("1 should be a rubric version"),
        pass_mark,
        questions,
    }
}

/// The triage rubric: `TRIAGE-01`, `TRIAGE-02` and `TRIAGE-03`, as in the triage table.
pub(crate) fn triage_rubric() -> Rubric {
    rubric(
        Gate::Triage,
        None,
        vec![
            predicate("TRIAGE-01", false, false),
            predicate("TRIAGE-02", true, false),
            predicate("TRIAGE-03", true, true),
        ],
    )
}

/// The plan rubric of the examples: 20 questions, with a pass mark of 85. `PLAN-01` and `PLAN-02`
/// block, `PLAN-03` to `PLAN-12` are non-blocking predicates that expect `true`, and `PLAN-13` to
/// `PLAN-20` are non-blocking scores with a minimum of 3.
pub(crate) fn plan_rubric() -> Rubric {
    let mut questions = vec![
        predicate("PLAN-01", true, true),
        predicate("PLAN-02", true, true),
    ];
    questions.extend((3..=12).map(|number| predicate(&format!("PLAN-{number:02}"), true, false)));
    questions
        .extend((13..=20).map(|number| score_question(&format!("PLAN-{number:02}"), 3, false)));
    rubric(Gate::Plan, Some(85), questions)
}

/// The tool watchdog rubric: `WATCH-01`.
pub(crate) fn watchdog_rubric() -> Rubric {
    rubric(
        Gate::ToolWatchdog,
        None,
        vec![predicate("WATCH-01", true, true)],
    )
}

/// The pull request review rubric of the examples: `REVIEW-01`, `SEC-01` and `FIX-01` as in the
/// table, and `QUAL-01`, a non-blocking score with a minimum of 3.
pub(crate) fn pr_review_rubric() -> Rubric {
    rubric(
        Gate::PrReview,
        None,
        vec![
            predicate("REVIEW-01", true, true),
            predicate("SEC-01", false, true),
            predicate("FIX-01", true, false),
            score_question("QUAL-01", 3, false),
        ],
    )
}

fn answered(answer: Answer, confidence: f64) -> Response {
    Response::Answered {
        answer,
        confidence: Confidence::try_from(confidence).expect("the value should be a confidence"),
    }
}

/// `true @ confidence`.
pub(crate) fn yes(confidence: f64) -> Response {
    answered(Answer::Predicate(true), confidence)
}

/// `false @ confidence`.
pub(crate) fn no(confidence: f64) -> Response {
    answered(Answer::Predicate(false), confidence)
}

/// `value @ confidence`, for a score question.
pub(crate) fn score(value: f64, confidence: f64) -> Response {
    answered(
        Answer::Score(Score::try_from(value).expect("the value should be a score")),
        confidence,
    )
}

/// A refusal.
pub(crate) fn refused() -> Response {
    Response::unreadable(UnreadableReason::Refused)
}

/// No answer.
pub(crate) fn missing() -> Response {
    Response::unreadable(UnreadableReason::Missing)
}

/// The provider of the answers.
pub(crate) fn provider() -> ProviderRef {
    ProviderRef::new("mock", "mock", "1")
}

/// A cache key.
pub(crate) fn cache_key() -> CacheKey {
    CacheKey::try_from("c0ffee".repeat(10) + "c0ff").expect("the cache key should be valid")
}

/// The answers that a decider returns to `rubric`: one record per question, in the order of the
/// rubric, with the last response that `given` names for it, or `default` otherwise.
pub(crate) fn answers_or(
    rubric: &Rubric,
    given: &[(&str, Response)],
    default: impl Fn(&Question) -> Response,
) -> ModelAnswers {
    ModelAnswers {
        gate: rubric.gate,
        rubric_version: rubric.version,
        provider: provider(),
        cache_key: cache_key(),
        answers: rubric
            .questions
            .iter()
            .map(|question| QuestionRecord {
                question: question.id.clone(),
                blocking: question.blocking,
                kind: question.kind,
                response: given
                    .iter()
                    .rev()
                    .find(|(given, _)| *given == question.id.as_str())
                    .map_or_else(|| default(question), |(_, response)| *response),
            })
            .collect(),
    }
}

/// The answers that a decider returns to `rubric`, with no answer to a question that `given` does
/// not name.
pub(crate) fn answers(rubric: &Rubric, given: &[(&str, Response)]) -> ModelAnswers {
    answers_or(rubric, given, |_| missing())
}
