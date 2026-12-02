// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The errors of a [`Conversation`](crate::Conversation).
//!
//! An error leaves the conversation as it was.

use krixis_core::id::ToolCallId;

use crate::conversation::TurnState;
use crate::messages::StopReason;

/// A call that does not fit the state of the conversation. It is a bug of the caller, not of the
/// model.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConversationError {
    /// [`start_turn`](crate::Conversation::start_turn) while a turn is in progress.
    #[error("a turn is in progress ({0:?}): finish it before starting another")]
    TurnInProgress(TurnState),
    /// [`request`](crate::Conversation::request) while no request is due: the conversation waits
    /// for a turn to start, or for tool results.
    #[error("no model request is due ({0:?})")]
    NotAwaitingModel(TurnState),
    /// A tool result for a call that the conversation does not wait for.
    #[error("tool call {0} is not waiting for a result")]
    UnknownToolCall(ToolCallId),
    /// A second result for the same tool call. A call that the policy checks deny already has its
    /// result.
    #[error("tool call {0} already has a result")]
    AlreadyAnswered(ToolCallId),
}

/// A reply that gives no step. The run treats the call as failed: the Durable Object sends
/// `CommandFailed` with the cost of the reply, and the command retries apply.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReplyError {
    /// [`apply_reply`](crate::Conversation::apply_reply) while no request was due.
    #[error("no model request is due ({0:?})")]
    NotAwaitingModel(TurnState),
    /// The reply has no `stop_reason`.
    #[error("the reply has no stop reason")]
    MissingStopReason,
    /// The model stopped for a reason that ends no step: `max_tokens`, `pause_turn`,
    /// `stop_sequence`, `model_context_window_exceeded` or a value that Krixis does not know. The
    /// reply may be cut, so none of its tool calls run.
    #[error("the model stopped with `{0}`, which ends no step")]
    Stopped(StopReason),
    /// The model refused to answer.
    #[error("the model refused to answer (category: {})", category.as_deref().unwrap_or("none"))]
    Refused {
        /// The policy category of the refusal, if the reply names one.
        category: Option<String>,
    },
    /// The reply has no content block, so the conversation cannot keep it.
    #[error("the reply has no content")]
    Empty,
    /// The model stopped with `tool_use`, but the reply has no `tool_use` block.
    #[error("the reply stops with `tool_use` but calls no tool")]
    NoToolUse,
    /// A content block is not an object with a `type`, or a `tool_use` block has no `id`, `name`
    /// or `input`.
    #[error("a content block of the reply is malformed")]
    MalformedBlock(#[source] serde_json::Error),
    /// Two `tool_use` blocks of the reply share an id.
    #[error("the reply calls tool {0} twice")]
    DuplicateToolCall(ToolCallId),
}
