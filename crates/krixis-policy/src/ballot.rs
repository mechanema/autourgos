// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The votes of a decision gate, and the decision it returns: section 7 of the specification,
//! "Aggregation".

use alloc::borrow::ToOwned as _;
use alloc::string::String;
use alloc::vec::Vec;

use krixis_core::decision::{AnswerRecord, DecisionRecord, ProviderRef, RubricRef, Verdict};
use krixis_core::gate::Gate;
use krixis_core::id::RunId;
use krixis_core::units::Timestamp;
use krixis_decider::{CacheKey, ModelAnswers, Question, QuestionId, Rubric};

use crate::error::GateError;
use crate::rubric::{check, rubric_id};

/// What casts a vote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoteSource {
    /// A question of the rubric, from its row of the gate's decision table.
    Question(QuestionId),
    /// The pass mark of the plan gate: `met` questions of the rubric met, out of `total`.
    PassMark {
        /// The questions met.
        met: usize,
        /// The questions of the rubric, blocking questions included.
        total: usize,
    },
    /// The security mark of triage, at the pull request review gate.
    SecurityMark,
    /// An error: the gate fails closed.
    FailClosed(GateError),
}

/// One vote of a decision gate: one outcome of that gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vote<O> {
    /// What casts the vote.
    pub source: VoteSource,
    /// The outcome it votes for.
    pub outcome: O,
}

impl<O> Vote<O> {
    /// The vote of `question`, from its row of the decision table.
    pub(crate) fn question(question: &Question, outcome: O) -> Self {
        Self {
            source: VoteSource::Question(question.id.clone()),
            outcome,
        }
    }
}

/// The decision of a gate: its verdict, the answer to each question with its band, and the votes.
///
/// Only the gate functions build it, so its verdict is always the most severe of its votes.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision<O> {
    rubric: RubricRef,
    outcome: O,
    verdict: Verdict,
    answers: Vec<AnswerRecord>,
    votes: Vec<Vote<O>>,
}

impl<O: Copy + Ord> Decision<O> {
    /// The decision of a gate with `votes`: the most severe vote, or `fail_closed` when nothing
    /// votes. `verdict` adds what the gate records next to the outcome.
    pub(crate) fn from_votes(
        rubric: &Rubric,
        answers: Vec<AnswerRecord>,
        votes: Vec<Vote<O>>,
        fail_closed: O,
        verdict: impl FnOnce(O) -> Verdict,
    ) -> Self {
        let outcome = votes
            .iter()
            .map(|vote| vote.outcome)
            .max()
            .unwrap_or(fail_closed);
        Self {
            rubric: RubricRef {
                id: rubric_id(rubric.gate).to_owned(),
                version: rubric.version,
            },
            outcome,
            verdict: verdict(outcome),
            answers,
            votes,
        }
    }
}

impl<O: Copy> Decision<O> {
    /// The outcome of the gate: the most severe vote.
    #[must_use]
    pub fn outcome(&self) -> O {
        self.outcome
    }
}

impl<O> Decision<O> {
    /// The rubric that the Decision Model answered: its id and its version.
    #[must_use]
    pub const fn rubric(&self) -> &RubricRef {
        &self.rubric
    }

    /// The verdict of the gate: the outcome, and what the gate records next to it.
    #[must_use]
    pub const fn verdict(&self) -> &Verdict {
        &self.verdict
    }

    /// The answer to each question of the rubric, in the order of the rubric, with its band.
    #[must_use]
    pub fn answers(&self) -> &[AnswerRecord] {
        &self.answers
    }

    /// Every vote: the fail-closed votes first, then one per question in the order of the rubric,
    /// then the pass mark or the security mark.
    #[must_use]
    pub fn votes(&self) -> &[Vote<O>] {
        &self.votes
    }

    /// The stored decision record, `decision_record.json` of section 8.
    ///
    /// The run's Durable Object passes in what the gate does not know: the run id, the position of
    /// the record in the run, the cache key and the provider of the call, and the time of the
    /// decision. The record has no `prev_hash`: the hash chain is not chosen yet (issue #17).
    #[must_use]
    pub fn into_record(
        self,
        run_id: RunId,
        seq: u64,
        cache_key: CacheKey,
        provider: ProviderRef,
        decided_at: Timestamp,
    ) -> DecisionRecord {
        DecisionRecord {
            run_id,
            seq,
            rubric: self.rubric,
            provider,
            cache_key: String::from(cache_key),
            answers: self.answers,
            verdict: self.verdict,
            prev_hash: None,
            decided_at,
        }
    }
}

/// One vote of `outcome` per error that makes `gate` fail closed on `rubric` and `answers`.
pub(crate) fn fail_closed<O: Copy>(
    gate: Gate,
    rubric: &Rubric,
    answers: &ModelAnswers,
    outcome: O,
) -> Vec<Vote<O>> {
    check(gate, rubric, answers)
        .into_iter()
        .map(|error| Vote {
            source: VoteSource::FailClosed(error),
            outcome,
        })
        .collect()
}
