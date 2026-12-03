// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The settings of the loop: configuration, not state.

use alloc::string::String;
use alloc::vec::Vec;

use krixis_agent::{ModelSettings, OutputLimit, PriceTable};
use krixis_core::gate::{Gate, HardGate};
use krixis_core::units::Cost;
use krixis_decider::Rubric;
use krixis_policy::Calibrations;
use serde::{Deserialize, Serialize};

/// The settings of the loop, the same for every event of a run.
///
/// They hold no secret: the host keeps its credentials in its own ports, such as the gateway token
/// of [`GatewayClient`](crate::gateway::GatewayClient).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// The model of the agents, and the maximum tokens of one reply.
    pub model: ModelSettings,
    /// The prices of the model, which turn the `usage` of each reply into a cost.
    pub prices: PriceTable,
    /// The estimate of one `CallDecider`, checked against the budget before the call. The
    /// deciders report no usage, so the run is charged this estimate.
    pub decider_estimate: Cost,
    /// The bytes added to the conversation of an agent before its next request, at most: the task
    /// of a turn or the results of tool calls. The estimate of a model call counts them.
    pub prompt_margin_bytes: u64,
    /// The largest tool output that a `tool_result` block holds, until the context strategy of
    /// issue #22 replaces it.
    pub output_limit: OutputLimit,
    /// The largest text of a finding, cut beyond it, and the largest patch that the pull request
    /// review gate reads: a longer patch is never cut for it, the call fails instead.
    pub context_limit: OutputLimit,
    /// The limits of the sandbox calls, and the rate that turns their run time into a cost.
    pub sandbox: SandboxSettings,
    /// The command of each hard gate that runs in the sandbox.
    #[serde(default)]
    pub hard_gates: HardGateCommands,
    /// The rubric of each decision gate.
    #[serde(default)]
    pub rubrics: Rubrics,
    /// The calibrated thresholds of the decision gates. A provider, model and rubric version with no
    /// calibration gets the uncalibrated defaults.
    #[serde(skip)]
    pub calibrations: Calibrations,
    /// The most commands that one wake runs. The next wake goes on, so that each wake stays within
    /// the wall time of an alarm handler.
    pub max_commands_per_wake: u32,
    /// No command starts once the wake has run this long, in milliseconds. An alarm handler has 15
    /// minutes of wall time: this bound plus the longest command, such as a model call up to its
    /// gateway timeout, must stay below it. A wake cut by the limit costs a retry of its command.
    pub max_wake_ms: u64,
}

/// The limits of the sandbox calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SandboxSettings {
    /// How long a command may run, in milliseconds. The agent kills it then.
    pub timeout_ms: u64,
    /// How long one request waits for a command to end, in milliseconds. A command that runs
    /// longer is polled on the next wakes.
    pub wait_ms: u64,
    /// The delay between two polls of a command that still runs, in milliseconds.
    pub poll_interval_ms: u64,
    /// How many bytes of standard output the agent keeps. `None` is the agent default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_limit: Option<u64>,
    /// How many bytes of standard error the agent keeps. `None` is the agent default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_limit: Option<u64>,
    /// How many bytes of a file `read_file` returns. `None` is the agent default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_max_bytes: Option<u64>,
    /// The largest patch, in bytes. `None` is the agent default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_max_bytes: Option<u64>,
    /// The cost of one second of command run time.
    pub cost_per_second: Cost,
}

impl SandboxSettings {
    /// The cost of `elapsed_ms` of run time, rounded up, so that the budget is never charged less
    /// than the time cost.
    #[must_use]
    pub fn cost(&self, elapsed_ms: u64) -> Cost {
        let total = u128::from(elapsed_ms).saturating_mul(u128::from(self.cost_per_second.0));
        Cost(u64::try_from(total.div_ceil(1_000)).unwrap_or(u64::MAX))
    }

    /// The estimate of one `CallSandbox`: the cost of a command that runs until its timeout
    /// (section 6, "Budget metering").
    #[must_use]
    pub fn estimate(&self) -> Cost {
        self.cost(self.timeout_ms)
    }
}

/// The argv of the format, lint and test hard gates, which run in the sandbox.
///
/// A gate with no command fails its `CallSandbox` with a clear error: no default runs in its place.
/// Where a managed repository declares its commands is open (issue #24).
///
/// The secret scan has no command here (issue #9). The sandbox agent runs gitleaks with an argv
/// and a configuration fixed in its image, on the stored patch: an argv from the settings or from
/// a managed repository could name another configuration, an ignore file, a baseline or another
/// program, and silence the gate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HardGateCommands {
    /// The formatter, in check mode, such as `cargo fmt --all -- --check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<Vec<String>>,
    /// The linter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lint: Option<Vec<String>>,
    /// The test suite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<Vec<String>>,
}

impl HardGateCommands {
    /// The argv of `gate`, if it has one. The secret scan has none: the sandbox agent fixes it.
    /// The final diff gate runs in the control plane, never in the sandbox.
    #[must_use]
    pub fn of(&self, gate: HardGate) -> Option<&[String]> {
        match gate {
            HardGate::Format => self.format.as_deref(),
            HardGate::Lint => self.lint.as_deref(),
            HardGate::Tests => self.tests.as_deref(),
            HardGate::SecretScan | HardGate::FinalDiff => None,
        }
    }
}

/// The rubric of each decision gate.
///
/// The rubrics are YAML files compiled to JSON at build time (section 7, "Rubrics"), which issue
/// #21 builds: until then the host passes them in. A gate with no rubric fails its `CallDecider`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rubrics {
    /// The triage gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triage: Option<Rubric>,
    /// The plan gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Rubric>,
    /// The tool watchdog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_watchdog: Option<Rubric>,
    /// The pull request review gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_review: Option<Rubric>,
}

impl Rubrics {
    /// The rubric of `gate`, if any.
    #[must_use]
    pub const fn of(&self, gate: Gate) -> Option<&Rubric> {
        match gate {
            Gate::Triage => self.triage.as_ref(),
            Gate::Plan => self.plan.as_ref(),
            Gate::ToolWatchdog => self.tool_watchdog.as_ref(),
            Gate::PrReview => self.pr_review.as_ref(),
        }
    }
}

#[cfg(test)]
mod tests {
    use krixis_core::units::Cost;
    use similar_asserts::assert_eq;

    use super::SandboxSettings;

    #[test]
    fn run_time_is_charged_per_millisecond_rounded_up() {
        let sandbox = SandboxSettings {
            timeout_ms: 60_000,
            wait_ms: 1_000,
            poll_interval_ms: 5_000,
            stdout_limit: None,
            stderr_limit: None,
            read_max_bytes: None,
            diff_max_bytes: None,
            cost_per_second: Cost(1_000),
        };

        assert_eq!(sandbox.cost(1), Cost(1));
        assert_eq!(sandbox.cost(1_500), Cost(1_500));
        assert_eq!(sandbox.estimate(), Cost(60_000));
    }
}
