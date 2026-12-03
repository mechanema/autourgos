// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The triage gate: section 7 of the specification, "Triage Gate".

use alloc::vec::Vec;

use krixis_core::decision::{QuestionKind, TriageVerdict, Verdict};
use krixis_core::gate::{Gate, TriageOutcome};
use krixis_decider::{ModelAnswers, Question, Rubric};

use crate::ballot::{Decision, Vote, fail_closed};
use crate::reading::Meeting::{DoesNotMeet, Meets};
use crate::reading::Reading::{Confident, Low, Uncertain};
use crate::reading::{Reading, read};
use crate::rubric::{TRIAGE_01, TRIAGE_02};
use crate::thresholds::Thresholds;

/// The row of the triage table that a question follows.
#[derive(Debug, Clone, Copy)]
enum Row {
    /// A blocking question, such as `TRIAGE-03`.
    Blocking,
    /// `TRIAGE-01`: is the intent a security change?
    Security,
    /// `TRIAGE-02`: is the change small enough for the light track?
    Complexity,
    /// Any other non-blocking question.
    Other,
}

impl Row {
    fn of(question: &Question) -> Self {
        let id = question.id.as_str();
        if id == TRIAGE_01 {
            Self::Security
        } else if id == TRIAGE_02 {
            Self::Complexity
        } else if question.blocking {
            Self::Blocking
        } else {
            Self::Other
        }
    }
}

/// The triage gate: the track of the run, or a question to the requester, or a human.
///
/// | Question           | Band      | Answer        | Vote                   |
/// | ------------------ | --------- | ------------- | ---------------------- |
/// | Blocking           | Confident | Meets         | `light`                |
/// | Blocking           | Confident | Does not meet | `clarify`              |
/// | Blocking           | Uncertain | Any           | `clarify`              |
/// | Blocking           | Low       | Any           | `escalate`             |
/// | `TRIAGE-01`        | Confident | `false`       | `light`                |
/// | `TRIAGE-01`        | Confident | `true`        | `full`, security mark  |
/// | `TRIAGE-01`        | Uncertain | Any           | `full`, security mark  |
/// | `TRIAGE-01`        | Low       | Any           | `full`, security mark  |
/// | `TRIAGE-02`        | Confident | `true`        | `light`                |
/// | `TRIAGE-02`        | Confident | `false`       | `full`                 |
/// | `TRIAGE-02`        | Uncertain | Any           | `full`                 |
/// | `TRIAGE-02`        | Low       | Any           | `full`                 |
/// | Other non-blocking | Any       | Any           | `light`, recorded only |
///
/// The gate returns the most severe vote: `escalate`, `clarify`, `full`, then `light`. The
/// security mark is set when `TRIAGE-01` is not confidently `false`, and on every error, which
/// escalates. It caps the pull request review gate at a draft.
#[must_use]
pub fn triage(
    rubric: &Rubric,
    thresholds: Thresholds,
    answers: &ModelAnswers,
) -> Decision<TriageOutcome> {
    let mut votes = fail_closed(Gate::Triage, rubric, answers, TriageOutcome::Escalate);
    // A rubric with no `TRIAGE-01` fails closed above, so the mark is set then too.
    let mut security_mark = !votes.is_empty();
    let mut records = Vec::with_capacity(rubric.questions.len());
    for question in &rubric.questions {
        let (record, reading) = read(question, answers, thresholds);
        let (outcome, marks) = vote(Row::of(question), question.kind, reading);
        security_mark |= marks;
        votes.push(Vote::question(question, outcome));
        records.push(record);
    }
    Decision::from_votes(rubric, records, votes, TriageOutcome::Escalate, |outcome| {
        Verdict::Triage(TriageVerdict {
            outcome,
            security_mark,
        })
    })
}

/// The vote of a question of `row` and `kind`, and whether it sets the security mark.
///
/// One arm per row of the table, in its order. A question that the table names with another kind
/// or expected answer follows no row: it votes `escalate`, sets the mark, and the rubric check adds
/// its own error.
const fn vote(row: Row, kind: QuestionKind, reading: Reading) -> (TriageOutcome, bool) {
    match (row, kind, reading) {
        (
            Row::Blocking,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(Meets),
        ) => (TriageOutcome::Light, false),
        (
            Row::Blocking,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(DoesNotMeet),
        ) => (TriageOutcome::Clarify, false),
        (
            Row::Blocking,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Uncertain(Meets | DoesNotMeet),
        ) => (TriageOutcome::Clarify, false),
        (Row::Blocking, QuestionKind::Predicate { .. } | QuestionKind::Score { .. }, Low) => {
            (TriageOutcome::Escalate, false)
        }
        // `TRIAGE-01` expects `false`: a `false` answer meets it, a `true` answer does not.
        (Row::Security, QuestionKind::Predicate { expected: false }, Confident(Meets)) => {
            (TriageOutcome::Light, false)
        }
        (Row::Security, QuestionKind::Predicate { expected: false }, Confident(DoesNotMeet)) => {
            (TriageOutcome::Full, true)
        }
        (
            Row::Security,
            QuestionKind::Predicate { expected: false },
            Uncertain(Meets | DoesNotMeet),
        ) => (TriageOutcome::Full, true),
        (Row::Security, QuestionKind::Predicate { expected: false }, Low) => {
            (TriageOutcome::Full, true)
        }
        (
            Row::Security,
            QuestionKind::Predicate { expected: true } | QuestionKind::Score { .. },
            Confident(Meets | DoesNotMeet) | Uncertain(Meets | DoesNotMeet) | Low,
        ) => (TriageOutcome::Escalate, true),
        // `TRIAGE-02` expects `true`: a `true` answer meets it, a `false` answer does not.
        (Row::Complexity, QuestionKind::Predicate { expected: true }, Confident(Meets)) => {
            (TriageOutcome::Light, false)
        }
        (Row::Complexity, QuestionKind::Predicate { expected: true }, Confident(DoesNotMeet)) => {
            (TriageOutcome::Full, false)
        }
        (
            Row::Complexity,
            QuestionKind::Predicate { expected: true },
            Uncertain(Meets | DoesNotMeet),
        ) => (TriageOutcome::Full, false),
        (Row::Complexity, QuestionKind::Predicate { expected: true }, Low) => {
            (TriageOutcome::Full, false)
        }
        (
            Row::Complexity,
            QuestionKind::Predicate { expected: false } | QuestionKind::Score { .. },
            Confident(Meets | DoesNotMeet) | Uncertain(Meets | DoesNotMeet) | Low,
        ) => (TriageOutcome::Escalate, false),
        (
            Row::Other,
            QuestionKind::Predicate { .. } | QuestionKind::Score { .. },
            Confident(Meets | DoesNotMeet) | Uncertain(Meets | DoesNotMeet) | Low,
        ) => (TriageOutcome::Light, false),
    }
}
