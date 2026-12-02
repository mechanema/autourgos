// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Where the policy verdict of each tool call comes from.
//!
//! `krixis-agent` writes no policy rule: the forbidden paths (issue #11) and the command allowlist
//! (issue #12) live in `krixis-policy`, and the run's Durable Object adapts them to
//! [`PolicyCheck`].

use krixis_core::gate::PolicyVerdict;
use krixis_core::run::Agent;

use crate::tool::ToolInput;

/// The policy checks of one tool call, before it reaches the sandbox.
///
/// [`Conversation::apply_reply`](crate::Conversation::apply_reply) asks it once for each sandbox
/// tool call of a reply, and puts the verdict in the [`ToolCall`] of the step. It answers a call
/// that the checks deny itself, so the Durable Object runs nothing for it.
///
/// A [`PolicyVerdict`] is a check that returns itself, for the tests and the local runner.
///
/// [`ToolCall`]: krixis_core::run::ToolCall
pub trait PolicyCheck {
    /// The verdict on `input`, a tool call of `agent`. The agent tells the read-only agents, the
    /// Architect and the Critic, from the Coder.
    fn verdict(&self, agent: Agent, input: &ToolInput) -> PolicyVerdict;
}

impl PolicyCheck for PolicyVerdict {
    fn verdict(&self, _agent: Agent, _input: &ToolInput) -> PolicyVerdict {
        *self
    }
}
