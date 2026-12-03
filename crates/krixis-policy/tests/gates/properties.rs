// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Property tests of the aggregation order and of the fail-closed rules.
//!
//! Each case is a valid rubric of one gate, with the questions of its table and up to three other
//! questions in a random order, random thresholds, and a random response to each question: an
//! answer of its kind, an unreadable answer, an answer of the other kind, or no record at all.

use alloc::collections::BTreeSet;

use krixis_core::decision::{
    Answer, AnswerRecord, Band, MinScore, QuestionKind, RubricVersion, Score, Verdict,
};
use krixis_core::gate::{Gate, PlanOutcome, PrReviewOutcome, TriageOutcome, WatchdogOutcome};
use krixis_decider::{
    Confidence, ModelAnswers, Question, QuestionRecord, Response, Rubric, UnreadableReason,
};
use krixis_policy::{Decision, Thresholds, VoteSource, plan, pr_review, tool_watchdog, triage};
use proptest::prelude::{BoxedStrategy, Just, Strategy, any};
use proptest::sample::{self, Index};
use proptest::{collection, prop_assert, prop_assert_eq, prop_oneof, proptest};

use super::harness::{cache_key, id, predicate, provider, rubric};

const GATES: [Gate; 4] = [Gate::Triage, Gate::Plan, Gate::ToolWatchdog, Gate::PrReview];

/// The outcomes of each gate, the least severe first: the "Aggregation" table of section 7, read
/// from right to left.
const TRIAGE_ORDER: [TriageOutcome; 4] = [
    TriageOutcome::Light,
    TriageOutcome::Full,
    TriageOutcome::Clarify,
    TriageOutcome::Escalate,
];
const PLAN_ORDER: [PlanOutcome; 3] = [
    PlanOutcome::Pass,
    PlanOutcome::Revise,
    PlanOutcome::Escalate,
];
const WATCHDOG_ORDER: [WatchdogOutcome; 2] = [WatchdogOutcome::Allow, WatchdogOutcome::Deny];
const PR_REVIEW_ORDER: [PrReviewOutcome; 4] = [
    PrReviewOutcome::Ready,
    PrReviewOutcome::Draft,
    PrReviewOutcome::Fix,
    PrReviewOutcome::Escalate,
];

const UNREADABLE: [UnreadableReason; 6] = [
    UnreadableReason::Missing,
    UnreadableReason::Refused,
    UnreadableReason::Duplicated,
    UnreadableReason::WrongKind,
    UnreadableReason::ScoreOutOfRange,
    UnreadableReason::InvalidConfidence,
];

/// The questions that the table of `gate` names, as the table gives them. `SEC-01` is optional.
fn named(gate: Gate, sec_01: bool) -> Vec<Question> {
    match gate {
        Gate::Triage => vec![
            predicate("TRIAGE-01", false, false),
            predicate("TRIAGE-02", true, false),
            predicate("TRIAGE-03", true, true),
        ],
        Gate::Plan => vec![
            predicate("PLAN-01", true, true),
            predicate("PLAN-02", true, true),
        ],
        Gate::ToolWatchdog => vec![predicate("WATCH-01", true, true)],
        Gate::PrReview => {
            let mut questions = vec![
                predicate("REVIEW-01", true, true),
                predicate("FIX-01", true, false),
            ];
            if sec_01 {
                questions.push(predicate("SEC-01", false, true));
            }
            questions
        }
    }
}

/// One case: a gate, its rubric, a response to each question of the rubric, the thresholds and the
/// security mark of triage.
#[derive(Debug, Clone)]
struct Case {
    rubric: Rubric,
    /// The response to each question of the rubric, in its order, or `None` for no record.
    responses: Vec<Option<Response>>,
    thresholds: Thresholds,
    security_mark: bool,
}

impl Case {
    fn answers(&self) -> ModelAnswers {
        ModelAnswers {
            gate: self.rubric.gate,
            rubric_version: self.rubric.version,
            provider: provider(),
            cache_key: cache_key(),
            answers: self
                .rubric
                .questions
                .iter()
                .zip(&self.responses)
                .filter_map(|(question, response)| {
                    response.map(|response| QuestionRecord {
                        question: question.id.clone(),
                        blocking: question.blocking,
                        kind: question.kind,
                        response,
                    })
                })
                .collect(),
        }
    }

    fn decide(&self) -> Outcome {
        decide(
            self.rubric.gate,
            &self.rubric,
            self.thresholds,
            &self.answers(),
            self.security_mark,
        )
    }
}

/// What a property reads of a decision.
#[derive(Debug, Clone, PartialEq)]
struct Outcome {
    /// The rank of the outcome in the aggregation order of the gate, the least severe first.
    severity: usize,
    /// The rank of the outcome that the verdict holds, or `None` for a verdict of another gate.
    verdict_severity: Option<usize>,
    /// The rank of each vote.
    votes: Vec<usize>,
    /// Whether the outcome is the most severe of the gate: `escalate`, or `deny`.
    fails_closed: bool,
    /// Whether a vote is an error.
    errors: bool,
    security_mark: bool,
    highlighted: BTreeSet<String>,
    unchecked: BTreeSet<String>,
    answers: Vec<AnswerRecord>,
}

impl Outcome {
    fn new<O: Copy + PartialEq>(
        decision: &Decision<O>,
        order: &[O],
        verdict: Option<O>,
        security_mark: bool,
        items: (&[String], &[String]),
    ) -> Self {
        let rank = |outcome: O| {
            order
                .iter()
                .position(|other| *other == outcome)
                .expect("every outcome should be in the order")
        };
        let severity = rank(decision.outcome());
        Self {
            severity,
            verdict_severity: verdict.map(rank),
            votes: decision
                .votes()
                .iter()
                .map(|vote| rank(vote.outcome))
                .collect(),
            fails_closed: severity + 1 == order.len(),
            errors: decision
                .votes()
                .iter()
                .any(|vote| matches!(vote.source, VoteSource::FailClosed(_))),
            security_mark,
            highlighted: items.0.iter().cloned().collect(),
            unchecked: items.1.iter().cloned().collect(),
            answers: decision.answers().to_vec(),
        }
    }

    /// What does not depend on the order of the questions.
    fn key(&self) -> (usize, bool, bool, BTreeSet<String>, BTreeSet<String>) {
        (
            self.severity,
            self.fails_closed,
            self.security_mark,
            self.highlighted.clone(),
            self.unchecked.clone(),
        )
    }

    fn answer(&self, question: &str) -> Option<&AnswerRecord> {
        self.answers.iter().find(|record| record.id == question)
    }
}

fn decide(
    gate: Gate,
    rubric: &Rubric,
    thresholds: Thresholds,
    answers: &ModelAnswers,
    security_mark: bool,
) -> Outcome {
    match gate {
        Gate::Triage => {
            let decision = triage(rubric, thresholds, answers);
            let (verdict, mark) = match decision.verdict() {
                Verdict::Triage(verdict) => (Some(verdict.outcome), verdict.security_mark),
                Verdict::Plan(_) | Verdict::ToolWatchdog(_) | Verdict::PrReview(_) => (None, false),
            };
            Outcome::new(&decision, &TRIAGE_ORDER, verdict, mark, (&[], &[]))
        }
        Gate::Plan => {
            let decision = plan(rubric, thresholds, answers);
            let verdict = match decision.verdict() {
                Verdict::Plan(outcome) => Some(*outcome),
                Verdict::Triage(_) | Verdict::ToolWatchdog(_) | Verdict::PrReview(_) => None,
            };
            Outcome::new(&decision, &PLAN_ORDER, verdict, false, (&[], &[]))
        }
        Gate::ToolWatchdog => {
            let decision = tool_watchdog(rubric, thresholds, answers);
            let verdict = match decision.verdict() {
                Verdict::ToolWatchdog(outcome) => Some(*outcome),
                Verdict::Triage(_) | Verdict::Plan(_) | Verdict::PrReview(_) => None,
            };
            Outcome::new(&decision, &WATCHDOG_ORDER, verdict, false, (&[], &[]))
        }
        Gate::PrReview => {
            let decision = pr_review(rubric, thresholds, answers, security_mark);
            match decision.verdict() {
                Verdict::PrReview(verdict) => Outcome::new(
                    &decision,
                    &PR_REVIEW_ORDER,
                    Some(verdict.outcome),
                    false,
                    (&verdict.highlighted, &verdict.unchecked),
                ),
                Verdict::Triage(_) | Verdict::Plan(_) | Verdict::ToolWatchdog(_) => {
                    Outcome::new(&decision, &PR_REVIEW_ORDER, None, false, (&[], &[]))
                }
            }
        }
    }
}

/// Whether the answer of `record` meets its question, or `None` when it has no readable answer.
fn meets(record: &AnswerRecord) -> Option<bool> {
    match (record.kind, record.answer?) {
        (QuestionKind::Predicate { expected }, Answer::Predicate(value)) => Some(value == expected),
        (QuestionKind::Score { min_score }, Answer::Score(score)) => {
            Some(score >= Score::from(min_score))
        }
        (QuestionKind::Predicate { .. }, Answer::Score(_))
        | (QuestionKind::Score { .. }, Answer::Predicate(_)) => None,
    }
}

/// Whether `record` is confident and meets its question.
fn confident_and_met(record: &AnswerRecord) -> bool {
    record.band == Band::Confident && meets(record) == Some(true)
}

// Strategies.

fn confidence() -> impl Strategy<Value = f64> {
    prop_oneof![
        3 => 0.0..=1.0_f64,
        1 => sample::select(vec![0.0, 0.44, 0.45, 0.89, 0.90, 1.0]),
    ]
}

fn answer(kind: QuestionKind) -> BoxedStrategy<Answer> {
    match kind {
        QuestionKind::Predicate { .. } => any::<bool>().prop_map(Answer::Predicate).boxed(),
        QuestionKind::Score { .. } => prop_oneof![
            1.0..=5.0_f64,
            sample::select(vec![1.0, 2.0, 2.5, 3.0, 4.0, 5.0]),
        ]
        .prop_map(|value| {
            Answer::Score(Score::try_from(value).expect("the value should be a score"))
        })
        .boxed(),
    }
}

fn answered(answer: Answer, confidence: f64) -> Response {
    Response::Answered {
        answer,
        confidence: Confidence::try_from(confidence).expect("the value should be a confidence"),
    }
}

/// The kind of the other kind of question, for answers of the wrong kind.
fn other_kind(kind: QuestionKind) -> QuestionKind {
    match kind {
        QuestionKind::Predicate { .. } => QuestionKind::Score {
            min_score: MinScore::try_from(3).expect("3 should be a minimum score"),
        },
        QuestionKind::Score { .. } => QuestionKind::Predicate { expected: true },
    }
}

/// What a decider returns for a question of `kind`: an answer of its kind, an unreadable answer,
/// an answer of the other kind, or no record at all.
fn response(kind: QuestionKind) -> impl Strategy<Value = Option<Response>> {
    prop_oneof![
        8 => (answer(kind), confidence()).prop_map(|(answer, confidence)| Some(answered(answer, confidence))),
        1 => sample::select(UNREADABLE.to_vec()).prop_map(|reason| Some(Response::unreadable(reason))),
        1 => (answer(other_kind(kind)), confidence()).prop_map(|(answer, confidence)| Some(answered(answer, confidence))),
        1 => Just(None),
    ]
}

fn question_kind() -> impl Strategy<Value = QuestionKind> {
    prop_oneof![
        any::<bool>().prop_map(|expected| QuestionKind::Predicate { expected }),
        (1_u8..=5).prop_map(|min_score| QuestionKind::Score {
            min_score: MinScore::try_from(min_score).expect("the value should be a minimum score"),
        }),
    ]
}

/// Up to three questions that no table names, blocking or not.
fn others() -> impl Strategy<Value = Vec<Question>> {
    collection::vec((any::<bool>(), question_kind()), 0..=3).prop_map(|questions| {
        questions
            .into_iter()
            .enumerate()
            .map(|(index, (blocking, kind))| {
                let value = format!("XTRA-{:02}", index + 1);
                Question {
                    id: id(&value),
                    text: format!("Question {value}?"),
                    kind,
                    blocking,
                }
            })
            .collect()
    })
}

fn thresholds() -> impl Strategy<Value = Thresholds> {
    prop_oneof![
        Just(Thresholds::default()),
        (0.0..=1.0_f64, 0.0..=1.0_f64).prop_filter_map("low should stay below high", |(a, b)| {
            Thresholds::new(a.max(b), a.min(b)).ok()
        }),
    ]
}

/// A valid rubric of one of `gates`, in a random order.
fn rubric_of(gates: Vec<Gate>) -> impl Strategy<Value = Rubric> {
    (sample::select(gates), any::<bool>(), others(), 1_u8..=100).prop_flat_map(
        |(gate, sec_01, others, pass_mark)| {
            let mut questions = named(gate, sec_01);
            questions.extend(others);
            Just(questions).prop_shuffle().prop_map(move |questions| {
                rubric(gate, (gate == Gate::Plan).then_some(pass_mark), questions)
            })
        },
    )
}

fn case_of(gates: Vec<Gate>) -> impl Strategy<Value = Case> {
    (rubric_of(gates), thresholds(), any::<bool>())
        .prop_flat_map(|(rubric, thresholds, security_mark)| {
            let responses: Vec<_> = rubric
                .questions
                .iter()
                .map(|question| response(question.kind))
                .collect();
            (
                Just(rubric),
                responses,
                Just(thresholds),
                Just(security_mark),
            )
        })
        .prop_map(|(rubric, responses, thresholds, security_mark)| Case {
            rubric,
            responses,
            thresholds,
            security_mark,
        })
}

fn case() -> impl Strategy<Value = Case> {
    case_of(GATES.to_vec())
}

/// A case, and the same case with its questions and their responses in another order.
fn case_and_permutation() -> impl Strategy<Value = (Case, Case)> {
    case().prop_flat_map(|case| {
        let pairs: Vec<_> = case
            .rubric
            .questions
            .iter()
            .cloned()
            .zip(case.responses.iter().copied())
            .collect();
        (Just(case), Just(pairs).prop_shuffle()).prop_map(|(case, pairs)| {
            let (questions, responses) = pairs.into_iter().unzip();
            let permuted = Case {
                rubric: Rubric {
                    questions,
                    ..case.rubric.clone()
                },
                responses,
                ..case.clone()
            };
            (case, permuted)
        })
    })
}

/// The ids of the questions of `gate` that the rubric must hold.
fn required(gate: Gate) -> Vec<&'static str> {
    match gate {
        Gate::Triage => vec!["TRIAGE-01", "TRIAGE-02", "TRIAGE-03"],
        Gate::Plan => vec!["PLAN-01", "PLAN-02"],
        Gate::ToolWatchdog => vec!["WATCH-01"],
        Gate::PrReview => vec!["REVIEW-01", "FIX-01"],
    }
}

proptest! {
    #[test]
    fn the_verdict_is_the_most_severe_vote(case in case()) {
        let outcome = case.decide();

        prop_assert_eq!(outcome.verdict_severity, Some(outcome.severity));
        prop_assert_eq!(outcome.votes.iter().max().copied(), Some(outcome.severity));
        prop_assert!(!outcome.errors, "a valid rubric should not fail closed on an error");
    }

    #[test]
    fn the_order_of_the_questions_does_not_change_the_verdict(
        (case, permuted) in case_and_permutation(),
    ) {
        prop_assert_eq!(case.decide().key(), permuted.decide().key());
    }

    #[test]
    fn an_unreadable_answer_never_lowers_the_severity_nor_clears_the_mark(
        case in case(),
        index in any::<Index>(),
        reason in proptest::option::of(sample::select(UNREADABLE.to_vec())),
    ) {
        let before = case.decide();
        let mut unreadable = case;
        let position = index.index(unreadable.responses.len());
        unreadable.responses[position] = reason.map(Response::unreadable);

        let after = unreadable.decide();

        prop_assert!(after.severity >= before.severity);
        prop_assert!(after.security_mark || !before.security_mark);
    }

    #[test]
    fn a_lower_confidence_never_lowers_the_severity_nor_clears_the_mark(
        case in case(),
        index in any::<Index>(),
        factor in 0.0..=1.0_f64,
    ) {
        let before = case.decide();
        let mut lowered = case;
        let position = index.index(lowered.responses.len());
        if let Some(Response::Answered { answer, confidence }) = lowered.responses[position] {
            lowered.responses[position] = Some(answered(answer, confidence.get() * factor));
        }

        let after = lowered.decide();

        prop_assert!(after.severity >= before.severity);
        prop_assert!(after.security_mark || !before.security_mark);
    }

    #[test]
    fn higher_thresholds_never_lower_the_severity_nor_clear_the_mark(
        case in case(),
        up_high in 0.0..=1.0_f64,
        up_low in 0.0..1.0_f64,
    ) {
        let (high, low) = (case.thresholds.high(), case.thresholds.low());
        let raised_high = high + (1.0 - high) * up_high;
        let raised_low = low + (raised_high - low) * up_low;
        let Ok(raised) = Thresholds::new(raised_high, raised_low) else {
            return Ok(());
        };
        let before = case.decide();
        let mut stricter = case;
        stricter.thresholds = raised;

        let after = stricter.decide();

        prop_assert!(after.severity >= before.severity);
        prop_assert!(after.security_mark || !before.security_mark);
    }

    #[test]
    fn a_blocking_question_in_the_low_band_fails_closed(case in case()) {
        let outcome = case.decide();

        if outcome.answers.iter().any(|record| record.blocking && record.band == Band::Low) {
            prop_assert!(outcome.fails_closed, "a blocking question in the low band should fail closed");
        }
    }

    #[test]
    fn answers_to_another_rubric_fail_closed(case in case(), choice in 0_u8..4, other in sample::select(GATES.to_vec())) {
        let mut answers = case.answers();
        match choice {
            0 => {
                answers.rubric_version = RubricVersion::try_from(answers.rubric_version.get() + 1)
                    .expect("the next version should be a rubric version");
            }
            1 if other != answers.gate => answers.gate = other,
            2 => {
                let unknown = predicate("ZZZ-99", true, false);
                answers.answers.push(QuestionRecord {
                    question: unknown.id,
                    blocking: unknown.blocking,
                    kind: unknown.kind,
                    response: answered(Answer::Predicate(true), 1.0),
                });
            }
            _ => match answers.answers.first_mut() {
                Some(record) => record.blocking = !record.blocking,
                None => answers.rubric_version = RubricVersion::try_from(9)
                    .expect("9 should be a rubric version"),
            },
        }

        let outcome = decide(case.rubric.gate, &case.rubric, case.thresholds, &answers, case.security_mark);

        prop_assert!(outcome.errors);
        prop_assert!(outcome.fails_closed, "answers to another rubric should fail closed");
    }

    #[test]
    fn a_rubric_without_a_question_of_its_table_fails_closed(case in case(), index in any::<Index>()) {
        let required = required(case.rubric.gate);
        let removed = required[index.index(required.len())];
        let mut broken = case;
        let position = broken
            .rubric
            .questions
            .iter()
            .position(|question| question.id.as_str() == removed)
            .expect("a valid rubric should hold every required question");
        broken.rubric.questions.remove(position);
        broken.responses.remove(position);

        let outcome = broken.decide();

        prop_assert!(outcome.errors);
        prop_assert!(outcome.fails_closed, "a rubric without {} should fail closed", removed);
        if broken.rubric.gate == Gate::Triage {
            prop_assert!(outcome.security_mark, "a triage that fails closed should set the mark");
        }
    }

    #[test]
    fn the_watchdog_allows_only_when_every_blocking_question_is_confident_and_met(
        case in case_of(vec![Gate::ToolWatchdog]),
    ) {
        let outcome = case.decide();
        let allowed = outcome
            .answers
            .iter()
            .filter(|record| record.blocking)
            .all(confident_and_met);

        prop_assert_eq!(outcome.severity == 0, allowed);
    }

    #[test]
    fn triage_sets_the_mark_unless_triage_01_is_confidently_false(
        case in case_of(vec![Gate::Triage]),
    ) {
        let outcome = case.decide();
        let record = outcome.answer("TRIAGE-01").expect("the rubric should hold TRIAGE-01");
        let confidently_false = record.band == Band::Confident
            && record.answer == Some(Answer::Predicate(false));

        prop_assert_eq!(outcome.security_mark, !confidently_false);
    }

    #[test]
    fn the_plan_passes_only_on_confident_blocking_answers_and_the_pass_mark(
        case in case_of(vec![Gate::Plan]),
    ) {
        let outcome = case.decide();
        let met = outcome.answers.iter().filter(|record| confident_and_met(record)).count();
        let total = outcome.answers.len();
        let pass_mark = usize::from(case.rubric.pass_mark.expect("a plan rubric should have a pass mark"));
        let blocking_met = outcome
            .answers
            .iter()
            .filter(|record| record.blocking)
            .all(confident_and_met);

        prop_assert_eq!(outcome.severity == 0, blocking_met && met * 100 >= pass_mark * total);
    }

    #[test]
    fn a_ready_pull_request_has_every_answer_read_and_met_and_no_security_mark(
        case in case_of(vec![Gate::PrReview]),
    ) {
        let outcome = case.decide();
        let others: Vec<_> = outcome
            .answers
            .iter()
            .filter(|record| !record.blocking && record.id != "FIX-01")
            .collect();
        let others_ids: BTreeSet<String> = others.iter().map(|record| record.id.clone()).collect();
        let ready = !case.security_mark
            && outcome.answers.iter().filter(|record| record.blocking).all(confident_and_met)
            && others.iter().all(|record| record.band != Band::Low && meets(record) == Some(true));

        prop_assert_eq!(outcome.severity == 0, ready);
        prop_assert!(outcome.highlighted.is_subset(&others_ids), "only other questions are highlighted");
        prop_assert!(outcome.unchecked.is_subset(&others_ids), "only other questions are unchecked");
    }
}
