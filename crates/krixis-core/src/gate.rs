// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Outcomes of the gates and checks of a run: section 6, "Gate Outcomes", of the specification.
//!
//! Each gate and each check has its own outcome set. `krixis-policy` returns these types, and the
//! run state machine reads them.
//!
//! The outcomes of a decision gate derive [`Ord`] in their order of severity, from the least to the
//! most severe, as in the "Aggregation" table of section 7. The most severe vote of a gate is
//! therefore the [`Iterator::max`] of its votes.

use serde::{Deserialize, Serialize};

/// A decision gate: a gate that asks a Decision Model the questions of a rubric.
///
/// It serializes as the `gate` field of a rubric and of a decision record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// When a run starts or resumes: the kind of intent, its complexity, the track, the need to
    /// clarify.
    Triage,
    /// After the Architect writes a plan: whether the plan meets its criteria.
    Plan,
    /// At each command that the allowlist marks for review: whether the command is safe.
    ToolWatchdog,
    /// After the hard gates and the Critic: a ready or a draft pull request, back to the Coder, or
    /// escalate.
    PrReview,
}

/// The track that triage picks. Both tracks write a plan, and the plan gate checks both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    /// A light plan: the same fields as a full plan, with fewer steps.
    Light,
    /// A full plan.
    Full,
}

/// The outcome of the triage gate, in order of severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageOutcome {
    /// Plan on the light track.
    Light,
    /// Plan on the full track.
    Full,
    /// Ask the requester a question.
    Clarify,
    /// Hand the run to a human.
    Escalate,
}

impl TriageOutcome {
    /// The track of a `light` or `full` outcome.
    #[must_use]
    pub const fn track(self) -> Option<Track> {
        match self {
            Self::Light => Some(Track::Light),
            Self::Full => Some(Track::Full),
            Self::Clarify | Self::Escalate => None,
        }
    }
}

/// The outcome of the plan gate, in order of severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanOutcome {
    /// The plan passes: the Coder starts.
    Pass,
    /// The Architect writes the plan again, while plan attempts are left.
    Revise,
    /// Hand the run to a human.
    Escalate,
}

/// The outcome of the tool watchdog, in order of severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogOutcome {
    /// The command runs.
    Allow,
    /// The command does not run. The agent gets the denial as the tool result.
    Deny,
}

/// The outcome of the pull request review gate, in order of severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrReviewOutcome {
    /// Open a ready pull request.
    Ready,
    /// Open a draft pull request.
    Draft,
    /// Send the run back to the Coder, while remediation rounds are left.
    Fix,
    /// Hand the run to a human, with no pull request.
    Escalate,
}

/// A hard gate: a deterministic check with a pass or fail result, and no model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardGate {
    /// The repository's formatter, in check mode. Runs in the sandbox.
    Format,
    /// The repository's linter. Runs in the sandbox.
    Lint,
    /// The repository's test suite. Runs in the sandbox.
    Tests,
    /// A secret scanner. Runs in the sandbox.
    SecretScan,
    /// The paths and file modes of the final diff, checked by `krixis-policy` in the control plane.
    FinalDiff,
}

impl HardGate {
    /// The hard gates that run in the sandbox, in their order. The final diff gate follows them.
    pub const SANDBOX: [Self; 4] = [Self::Format, Self::Lint, Self::Tests, Self::SecretScan];

    /// The sandbox gate that runs after this one, if any.
    #[must_use]
    pub const fn next_in_sandbox(self) -> Option<Self> {
        match self {
            Self::Format => Some(Self::Lint),
            Self::Lint => Some(Self::Tests),
            Self::Tests => Some(Self::SecretScan),
            Self::SecretScan | Self::FinalDiff => None,
        }
    }
}

/// The outcome of a hard gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardGateOutcome {
    /// The check passes.
    Pass,
    /// The check fails: the run goes back to the Coder while remediation rounds are left.
    Fail,
}

/// The outcome of the Critic's review of the patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriticOutcome {
    /// The patch goes to the pull request review gate.
    Approve,
    /// The run goes back to the Coder while remediation rounds are left.
    Changes,
}

/// The verdict of the policy checks on one tool call: the command allowlist and the path checks of
/// section 7.
///
/// The run's Durable Object computes it with `krixis-policy` before it passes the tool call in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyVerdict {
    /// The tool call runs in the sandbox.
    Allow,
    /// The tool watchdog decides whether the tool call runs.
    Review,
    /// The tool call does not run. The agent gets the denial as the tool result.
    Deny,
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{Gate, HardGate, PlanOutcome, PrReviewOutcome, TriageOutcome, WatchdogOutcome};

    #[test]
    fn the_most_severe_vote_is_the_maximum() {
        let triage = [
            TriageOutcome::Full,
            TriageOutcome::Clarify,
            TriageOutcome::Light,
        ];
        assert_eq!(triage.into_iter().max(), Some(TriageOutcome::Clarify));
        assert!(
            TriageOutcome::Escalate > TriageOutcome::Clarify,
            "escalate is the most severe"
        );
        assert!(
            PlanOutcome::Escalate > PlanOutcome::Revise,
            "escalate is more severe than revise"
        );
        assert!(
            PlanOutcome::Revise > PlanOutcome::Pass,
            "revise is more severe than pass"
        );
        assert!(
            WatchdogOutcome::Deny > WatchdogOutcome::Allow,
            "deny is more severe than allow"
        );
        assert!(
            PrReviewOutcome::Escalate > PrReviewOutcome::Fix,
            "escalate is more severe than fix"
        );
        assert!(
            PrReviewOutcome::Fix > PrReviewOutcome::Draft,
            "fix is more severe than draft"
        );
        assert!(
            PrReviewOutcome::Draft > PrReviewOutcome::Ready,
            "draft is more severe than ready"
        );
    }

    #[test]
    fn the_sandbox_gates_run_in_order() {
        let mut order = vec![HardGate::SANDBOX[0]];
        while let Some(next) = order.last().and_then(|gate| gate.next_in_sandbox()) {
            order.push(next);
        }
        assert_eq!(order, HardGate::SANDBOX.to_vec());
    }

    #[test]
    fn outcomes_serialize_in_snake_case() {
        let json = serde_json::to_string(&Gate::ToolWatchdog).expect("a gate should serialize");
        assert_eq!(json, "\"tool_watchdog\"");
        let json = serde_json::to_string(&Gate::PrReview).expect("a gate should serialize");
        assert_eq!(json, "\"pr_review\"");
    }
}
