// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The events that the run state machine takes: section 6, "Events and Commands".

use serde::{Deserialize, Serialize};

use super::command::Timer;
use super::config::RunConfig;
use crate::decision::DecisionRecord;
use crate::gate::{CriticOutcome, HardGateOutcome, PolicyVerdict};
use crate::id::{CommandId, EventId, Login, PatchHash, RunId, ToolCallId};
use crate::units::{Cost, Timestamp};

/// An event, with what the run's Durable Object knows when it applies it.
///
/// The state machine reads no clock and no storage: the Durable Object passes the current time, the
/// kill switch and the cost estimates in with each event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    /// The event id. The Durable Object drops an event whose id it already applied, before the
    /// state machine sees it.
    pub id: EventId,
    /// The current time.
    pub now: Timestamp,
    /// The kill switch, as the Durable Object read it for this event.
    pub kill_switch: KillSwitch,
    /// The estimates of the next calls, checked against the budget before each call.
    pub estimates: Estimates,
    /// The event.
    pub event: Event,
}

/// The global kill switch (section 10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillSwitch {
    /// Runs make calls.
    #[default]
    Off,
    /// Runs hold their next model, Decision Model or GitHub call, and new runs do not start.
    On,
}

/// Upper bounds of the cost of the next calls.
///
/// The estimate of a model call covers the prompt and the maximum output. The estimate of a sandbox
/// call covers the timeout of the command. The Durable Object computes them from its price table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Estimates {
    /// The estimate of the next `CallModel`.
    pub model_call: Cost,
    /// The estimate of the next `CallDecider`.
    pub decider_call: Cost,
    /// The estimate of the next `CallSandbox`.
    pub sandbox_call: Cost,
}

/// An input to the run state machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// The queue consumer delivers an intent, after the ingress checks. It creates the run in
    /// `Triage`.
    IntentReceived(Start),
    /// The queue consumer delivers a `created` comment that the ingress allowed. It resumes a run
    /// in `AwaitingHuman`, and is ignored in every other state.
    HumanReplied {
        /// The author of the comment.
        author: Login,
        /// The rule that allowed the author to resume the run.
        rule: Resumer,
    },
    /// The queue consumer delivers an `unlabeled` event for the trigger label. It moves a run that
    /// is not terminal to `Closed`, and is ignored in a terminal state.
    LabelRemoved,
    /// The result of `CallModel`: the next step of the agent, or the end of its turn. It charges
    /// the usage.
    ModelReplied {
        /// The command that this event answers.
        command: CommandId,
        /// The cost of the usage that the call reports, or `None` when it reports none.
        cost: Option<Cost>,
        /// What the model asks for.
        step: AgentStep,
    },
    /// The result of `CallDecider`: the outcome of a decision gate, with its decision record. It
    /// charges the usage.
    DecisionMade {
        /// The command that this event answers.
        command: CommandId,
        /// The cost of the usage that the call reports, or `None` when it reports none.
        cost: Option<Cost>,
        /// The decision record, with the verdict of the gate.
        record: Box<DecisionRecord>,
    },
    /// The result of `CallSandbox`: a tool result, a hard gate result or the patch. It charges the
    /// run time.
    SandboxReplied {
        /// The command that this event answers.
        command: CommandId,
        /// The cost of the run time, or `None` when the sandbox reports none.
        cost: Option<Cost>,
        /// The result.
        reply: SandboxReply,
    },
    /// The result of `WriteArtifact` or `WriteGitHub`.
    WriteDone {
        /// The command that this event answers.
        command: CommandId,
    },
    /// A command returned an error or timed out. The run sends it again after a delay, or escalates
    /// when its retries run out.
    CommandFailed {
        /// The command that failed.
        command: CommandId,
        /// The cost of the usage that the call reports, or `None` when it reports none.
        cost: Option<Cost>,
    },
    /// A row of the schedule table is due.
    TimerFired {
        /// The timer.
        timer: Timer,
    },
}

impl Event {
    /// The kind of the event, without its data.
    #[must_use]
    pub const fn kind(&self) -> EventKind {
        match self {
            Self::IntentReceived(_) => EventKind::IntentReceived,
            Self::HumanReplied { .. } => EventKind::HumanReplied,
            Self::LabelRemoved => EventKind::LabelRemoved,
            Self::ModelReplied { .. } => EventKind::ModelReplied,
            Self::DecisionMade { .. } => EventKind::DecisionMade,
            Self::SandboxReplied { .. } => EventKind::SandboxReplied,
            Self::WriteDone { .. } => EventKind::WriteDone,
            Self::CommandFailed { .. } => EventKind::CommandFailed,
            Self::TimerFired { .. } => EventKind::TimerFired,
        }
    }
}

/// The kind of an [`Event`], without its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// [`Event::IntentReceived`].
    IntentReceived,
    /// [`Event::HumanReplied`].
    HumanReplied,
    /// [`Event::LabelRemoved`].
    LabelRemoved,
    /// [`Event::ModelReplied`].
    ModelReplied,
    /// [`Event::DecisionMade`].
    DecisionMade,
    /// [`Event::SandboxReplied`].
    SandboxReplied,
    /// [`Event::WriteDone`].
    WriteDone,
    /// [`Event::CommandFailed`].
    CommandFailed,
    /// [`Event::TimerFired`].
    TimerFired,
}

/// What a run needs to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    /// The run identifier.
    pub run_id: RunId,
    /// The login of the person whose label started the run. It is not the issue author.
    pub requester: Login,
    /// The limits and the settings of the run.
    pub config: RunConfig,
}

/// The rule that allows the author of a comment to resume a run (ADR-0003).
///
/// The ingress checks it, and only the ingress holds the maintainer list and the role lookup
/// credential. The ingress also checks that the requester still passes the rules that start a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resumer {
    /// The author is the requester. The state machine checks the login against the requester of the
    /// run.
    Requester,
    /// The author has the Maintain or Admin role on the repository, or is on the static maintainer
    /// list.
    Maintainer,
}

/// The step that a model asks for, in its reply to `CallModel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStep {
    /// The model asks for these tool calls. They run one by one, then the agent takes its next
    /// step.
    ToolCalls(Vec<ToolCall>),
    /// The Architect ended its turn with a plan.
    PlanWritten,
    /// The Coder ended its turn: the code is ready for the patch.
    CodeWritten,
    /// The Critic ended its turn with its review.
    Reviewed(CriticOutcome),
}

/// One tool call that a model asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// The tool call.
    pub id: ToolCallId,
    /// The verdict of the policy checks on the call, computed by the Durable Object with
    /// `krixis-policy`.
    pub policy: PolicyVerdict,
}

/// The result of a sandbox call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxReply {
    /// A tool ran. The Durable Object keeps its output for the agent.
    Tool,
    /// A hard gate command ran.
    HardGate(HardGateOutcome),
    /// The patch of the `Coding` iteration.
    Patch(PatchInfo),
}

/// The patch of a `Coding` iteration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchInfo {
    /// The SHA-256 hash of the patch against the base commit.
    pub hash: PatchHash,
    /// The outcome of the final diff gate on the patch.
    ///
    /// The final diff gate runs in the control plane, not in the sandbox. The Durable Object runs
    /// it with `krixis-policy` when the patch arrives, and the run reads it after the sandbox
    /// gates.
    pub final_diff: HardGateOutcome,
}
