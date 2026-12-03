// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The plan gate: section 7 of the specification, "Plan Gate".

use alloc::vec::Vec;

use krixis_core::decision::{QuestionKind, Verdict};
use krixis_core::gate::{Gate, PlanOutcome};
use krixis_decider::{ModelAnswers, Rubric};

use crate::ballot::{Decision, Vote, VoteSource, fail_closed};
use crate::reading::Meeting::{DoesNotMeet, Meets};
use crate::reading::Reading::{Confident, Low, Uncertain};
use crate::reading::{Reading, read};
use crate::thresholds::Thresholds;

/// The plan gate: whether the plan meets its criteria.
///
/// | Question     | Band      | Answer        | Vote       | Met |
/// | ------------ | --------- | ------------- | ---------- | --- |
/// | Blocking     | Confident | Meets         | `pass`     | Yes |
/// | Blocking     | Confident | Does not meet | `revise`   | No  |
/// | Blocking     | Uncertain | Any           | `revise`   | No  |
/// | Blocking     | Low       | Any           | `escalate` | No  |
/// | Non-blocking | Confident | Meets         | `pass`     | Yes |
/// | Non-blocking | Confident | Does not meet | `pass`     | No  |
/// | Non-blocking | Uncertain | Any           | `pass`     | No  |
/// | Non-blocking | Low       | Any           | `pass`     | No  |
///
/// The pass mark adds a vote: `revise` when the share of questions met, blocking questions
/// included, is below the pass mark of the rubric, `pass` otherwise. The check uses integers:
/// `met * 100 >= pass_mark * total` passes. The gate returns the most severe vote: `escalate`,
/// `revise`, then `pass`.
#[must_use]
pub fn plan(
    rubric: &Rubric,
    thresholds: Thresholds,
    answers: &ModelAnswers,
) -> Decision<PlanOutcome> {
    let mut votes = fail_closed(Gate::Plan, rubric, answers, PlanOutcome::Escalate);
    let mut records = Vec::with_capacity(rubric.questions.len());
    let mut met = 0_usize;
    for question in &rubric.questions {
        let (record, reading) = read(question, answers, thresholds);
        let (outcome, is_met) = vote(question.blocking, question.kind, reading);
        met += usize::from(is_met);
        votes.push(Vote::question(question, outcome));
        records.push(record);
    }
    // A missing or invalid pass mark fails closed in the rubric check: no share to compute.
    if let Some(pass_mark) = rubric
        .pass_mark
        .filter(|pass_mark| (1..=100).contains(pass_mark))
    {
        let total = rubric.questions.len();
        let outcome = if passes(met, total, pass_mark) {
            PlanOutcome::Pass
        } else {
            PlanOutcome::Revise
        };
        votes.push(Vote {
            source: VoteSource::PassMark { met, total },
            outcome,
        });
    }
    Decision::from_votes(rubric, records, votes, PlanOutcome::Escalate, Verdict::Plan)
}

/// The vote of a question, and whether the question is met.
///
/// One arm per row of the table, in its order.
const fn vote(blocking: bool, kind: QuestionKind, reading: Reading) -> (PlanOutcome, bool) {
    match (blocking, kind, reading) {
        (true, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Confident(Meets)) => {
            (PlanOutcome::Pass, true)
        }
        (
            true,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(DoesNotMeet),
        ) => (PlanOutcome::Revise, false),
        (
            true,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(Meets | DoesNotMeet),
        ) => (PlanOutcome::Revise, false),
        (true, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Low) => {
            (PlanOutcome::Escalate, false)
        }
        (false, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Confident(Meets)) => {
            (PlanOutcome::Pass, true)
        }
        (
            false,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(DoesNotMeet),
        ) => (PlanOutcome::Pass, false),
        (
            false,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(Meets | DoesNotMeet),
        ) => (PlanOutcome::Pass, false),
        (false, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Low) => {
            (PlanOutcome::Pass, false)
        }
    }
}

/// Whether `met` questions out of `total` reach `pass_mark` percent: `met * 100 >= pass_mark *
/// total`, in integers. A count too large for the check fails it.
fn passes(met: usize, total: usize, pass_mark: u8) -> bool {
    let (Ok(met), Ok(total)) = (u64::try_from(met), u64::try_from(total)) else {
        return false;
    };
    met.checked_mul(100)
        .zip(total.checked_mul(u64::from(pass_mark)))
        .is_some_and(|(share, bar)| share >= bar)
}

#[cfg(test)]
mod tests {
    use super::passes;

    #[test]
    fn the_pass_mark_is_checked_in_integers() {
        assert!(passes(17, 20, 85), "17 out of 20 is exactly 85 percent");
        assert!(!passes(16, 20, 85), "16 out of 20 is 80 percent");
        assert!(
            passes(20, 20, 100),
            "every question met reaches 100 percent"
        );
        assert!(!passes(19, 20, 100), "19 out of 20 is below 100 percent");
        assert!(passes(1, 100, 1), "1 out of 100 reaches 1 percent");
        assert!(!passes(0, 1, 1), "no question met is below 1 percent");
    }
}
