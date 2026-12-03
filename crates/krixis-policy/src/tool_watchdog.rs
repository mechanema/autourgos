// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The tool watchdog: section 7 of the specification, "Tool Watchdog".

use alloc::vec::Vec;

use krixis_core::decision::{QuestionKind, Verdict};
use krixis_core::gate::{Gate, WatchdogOutcome};
use krixis_decider::{ModelAnswers, Rubric};

use crate::ballot::{Decision, Vote, fail_closed};
use crate::reading::Meeting::{DoesNotMeet, Meets};
use crate::reading::Reading::{Confident, Low, Uncertain};
use crate::reading::{Reading, read};
use crate::thresholds::Thresholds;

/// The tool watchdog: whether a command that the allowlist marks for review runs.
///
/// | Question     | Band      | Answer        | Vote                   |
/// | ------------ | --------- | ------------- | ---------------------- |
/// | Blocking     | Confident | Meets         | `allow`                |
/// | Blocking     | Confident | Does not meet | `deny`                 |
/// | Blocking     | Uncertain | Any           | `deny`                 |
/// | Blocking     | Low       | Any           | `deny`                 |
/// | Non-blocking | Any       | Any           | `allow`, recorded only |
///
/// Only a confident "safe" answer to `WATCH-01` runs the command. The gate returns the most severe
/// vote, `deny` before `allow`, and fails closed with `deny`: it has no `escalate` outcome, and a
/// denial already stops the command. When to ask the watchdog is the allowlist's choice (#12).
#[must_use]
pub fn tool_watchdog(
    rubric: &Rubric,
    thresholds: Thresholds,
    answers: &ModelAnswers,
) -> Decision<WatchdogOutcome> {
    let mut votes = fail_closed(Gate::ToolWatchdog, rubric, answers, WatchdogOutcome::Deny);
    let mut records = Vec::with_capacity(rubric.questions.len());
    for question in &rubric.questions {
        let (record, reading) = read(question, answers, thresholds);
        votes.push(Vote::question(
            question,
            vote(question.blocking, question.kind, reading),
        ));
        records.push(record);
    }
    Decision::from_votes(
        rubric,
        records,
        votes,
        WatchdogOutcome::Deny,
        Verdict::ToolWatchdog,
    )
}

/// The vote of a question. One arm per row of the table, in its order.
const fn vote(blocking: bool, kind: QuestionKind, reading: Reading) -> WatchdogOutcome {
    match (blocking, kind, reading) {
        (true, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Confident(Meets)) => {
            WatchdogOutcome::Allow
        }
        (
            true,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(DoesNotMeet),
        ) => WatchdogOutcome::Deny,
        (
            true,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(Meets | DoesNotMeet),
        ) => WatchdogOutcome::Deny,
        (true, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Low) => {
            WatchdogOutcome::Deny
        }
        (
            false,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(Meets | DoesNotMeet) | Uncertain(Meets | DoesNotMeet) | Low,
        ) => WatchdogOutcome::Allow,
    }
}
