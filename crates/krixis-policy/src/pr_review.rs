// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The pull request review gate: section 7 of the specification, "Pull Request Review Gate".

use alloc::borrow::ToOwned as _;
use alloc::vec::Vec;

use krixis_core::decision::{PrReviewVerdict, QuestionKind, Verdict};
use krixis_core::gate::{Gate, PrReviewOutcome};
use krixis_decider::{ModelAnswers, Question, Rubric};

use crate::ballot::{Decision, Vote, VoteSource, fail_closed};
use crate::reading::Meeting::{DoesNotMeet, Meets};
use crate::reading::Reading::{Confident, Low, Uncertain};
use crate::reading::{Reading, read};
use crate::rubric::FIX_01;
use crate::thresholds::Thresholds;

/// The row of the pull request review table that a question follows.
#[derive(Debug, Clone, Copy)]
enum Row {
    /// A blocking question: `REVIEW-01`, `SEC-01` when the rubric has it, or another one.
    Blocking,
    /// `FIX-01`, the remediation choice. It counts only when a blocking question votes `fix`.
    Remediation {
        /// Whether a blocking question votes `fix`.
        fix_asked: bool,
    },
    /// Any other non-blocking question.
    Other,
}

impl Row {
    fn of(question: &Question, fix_asked: bool) -> Self {
        if question.id.as_str() == FIX_01 {
            Self::Remediation { fix_asked }
        } else if question.blocking {
            Self::Blocking
        } else {
            Self::Other
        }
    }
}

/// What the pull request description says of a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    /// Nothing.
    Plain,
    /// The answer does not meet the question.
    Highlighted,
    /// The answer is in the low band: nobody checked the item.
    Unchecked,
}

/// The pull request review gate: a ready or a draft pull request, back to the Coder, or a human.
///
/// | Question                                   | Band      | Answer        | Vote                           |
/// | ------------------------------------------ | --------- | ------------- | ------------------------------ |
/// | Blocking                                   | Confident | Meets         | `ready`                        |
/// | Blocking                                   | Confident | Does not meet | `fix`                          |
/// | Blocking                                   | Uncertain | Any           | `escalate`                     |
/// | Blocking                                   | Low       | Any           | `escalate`                     |
/// | `FIX-01`, a blocking question votes `fix`  | Confident | `true`        | `fix`                          |
/// | `FIX-01`, a blocking question votes `fix`  | Confident | `false`       | `escalate`                     |
/// | `FIX-01`, a blocking question votes `fix`  | Uncertain | Any           | `escalate`                     |
/// | `FIX-01`, a blocking question votes `fix`  | Low       | Any           | `escalate`                     |
/// | `FIX-01`, no blocking question votes `fix` | Any       | Any           | `ready`, recorded only         |
/// | Other non-blocking                         | Confident | Meets         | `ready`                        |
/// | Other non-blocking                         | Confident | Does not meet | `draft`, item highlighted      |
/// | Other non-blocking                         | Uncertain | Meets         | `ready`                        |
/// | Other non-blocking                         | Uncertain | Does not meet | `draft`, item highlighted      |
/// | Other non-blocking                         | Low       | Any           | `draft`, item marked unchecked |
/// | Triage security mark                       | Not used  | Set           | `draft`                        |
/// | Triage security mark                       | Not used  | Not set       | `ready`                        |
///
/// `security_mark` is the security mark of the last triage decision record of the run. The gate
/// returns the most severe vote: `escalate`, `fix`, `draft`, then `ready`. So `ready` needs every
/// blocking question confident and met, no other answer that is unreadable or does not meet its
/// question, `FIX-01` aside, and no security mark. The verdict lists the highlighted and the
/// unchecked items, which only the other non-blocking questions give.
#[must_use]
pub fn pr_review(
    rubric: &Rubric,
    thresholds: Thresholds,
    answers: &ModelAnswers,
    security_mark: bool,
) -> Decision<PrReviewOutcome> {
    let mut votes = fail_closed(Gate::PrReview, rubric, answers, PrReviewOutcome::Escalate);
    let (records, readings): (Vec<_>, Vec<_>) = rubric
        .questions
        .iter()
        .map(|question| read(question, answers, thresholds))
        .unzip();
    // `FIX-01` follows the votes of the blocking questions, so they vote first.
    let fix_asked = rubric
        .questions
        .iter()
        .zip(&readings)
        .any(|(question, reading)| {
            matches!(Row::of(question, false), Row::Blocking)
                && vote(Row::Blocking, question.kind, *reading).0 == PrReviewOutcome::Fix
        });
    let mut highlighted = Vec::new();
    let mut unchecked = Vec::new();
    for (question, reading) in rubric.questions.iter().zip(readings) {
        let (outcome, item) = vote(Row::of(question, fix_asked), question.kind, reading);
        match item {
            Item::Plain => {}
            Item::Highlighted => highlighted.push(question.id.as_str().to_owned()),
            Item::Unchecked => unchecked.push(question.id.as_str().to_owned()),
        }
        votes.push(Vote::question(question, outcome));
    }
    votes.push(Vote {
        source: VoteSource::SecurityMark,
        outcome: if security_mark {
            PrReviewOutcome::Draft
        } else {
            PrReviewOutcome::Ready
        },
    });
    Decision::from_votes(
        rubric,
        records,
        votes,
        PrReviewOutcome::Escalate,
        |outcome| {
            Verdict::PrReview(PrReviewVerdict {
                outcome,
                highlighted,
                unchecked,
            })
        },
    )
}

/// The vote of a question, and what the pull request description says of it.
///
/// One arm per row of the table, in its order. A `FIX-01` of another kind or expected answer than
/// the table's follows no row: it votes `escalate`, and the rubric check adds its own error.
const fn vote(row: Row, kind: QuestionKind, reading: Reading) -> (PrReviewOutcome, Item) {
    match (row, kind, reading) {
        (
            Row::Blocking,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(Meets),
        ) => (PrReviewOutcome::Ready, Item::Plain),
        (
            Row::Blocking,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(DoesNotMeet),
        ) => (PrReviewOutcome::Fix, Item::Plain),
        (
            Row::Blocking,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(Meets | DoesNotMeet),
        ) => (PrReviewOutcome::Escalate, Item::Plain),
        (Row::Blocking, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Low) => {
            (PrReviewOutcome::Escalate, Item::Plain)
        }
        // `FIX-01` expects `true`: a `true` answer meets it, a `false` answer does not.
        (
            Row::Remediation { fix_asked: true },
            QuestionKind::Predicate { expected: true },
            Confident(Meets),
        ) => (PrReviewOutcome::Fix, Item::Plain),
        (
            Row::Remediation { fix_asked: true },
            QuestionKind::Predicate { expected: true },
            Confident(DoesNotMeet),
        ) => (PrReviewOutcome::Escalate, Item::Plain),
        (
            Row::Remediation { fix_asked: true },
            QuestionKind::Predicate { expected: true },
            Uncertain(Meets | DoesNotMeet),
        ) => (PrReviewOutcome::Escalate, Item::Plain),
        (Row::Remediation { fix_asked: true }, QuestionKind::Predicate { expected: true }, Low) => {
            (PrReviewOutcome::Escalate, Item::Plain)
        }
        (
            Row::Remediation { fix_asked: false },
            QuestionKind::Predicate { expected: true },
            Confident(Meets | DoesNotMeet) | Uncertain(Meets | DoesNotMeet) | Low,
        ) => (PrReviewOutcome::Ready, Item::Plain),
        (
            Row::Remediation {
                fix_asked: true | false,
            },
            QuestionKind::Predicate { expected: false } | QuestionKind::Score { .. },
            Confident(Meets | DoesNotMeet) | Uncertain(Meets | DoesNotMeet) | Low,
        ) => (PrReviewOutcome::Escalate, Item::Plain),
        (
            Row::Other,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(Meets),
        ) => (PrReviewOutcome::Ready, Item::Plain),
        (
            Row::Other,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(DoesNotMeet),
        ) => (PrReviewOutcome::Draft, Item::Highlighted),
        (
            Row::Other,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(Meets),
        ) => (PrReviewOutcome::Ready, Item::Plain),
        (
            Row::Other,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(DoesNotMeet),
        ) => (PrReviewOutcome::Draft, Item::Highlighted),
        (Row::Other, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Low) => {
            (PrReviewOutcome::Draft, Item::Unchecked)
        }
    }
}
