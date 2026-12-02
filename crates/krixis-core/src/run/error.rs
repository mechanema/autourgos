// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The errors of the run state machine.

use thiserror::Error;

use super::command::Timer;
use super::event::EventKind;
use crate::id::{CommandId, Login};

/// An event that the run state machine rejects. The state is left as it was.
///
/// The run's Durable Object logs the error and drops the event. It never stores a state for it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TransitionError {
    /// The run does not exist yet, and the event is not `IntentReceived`.
    #[error("the run does not exist yet: {0:?} cannot create it")]
    NotStarted(EventKind),
    /// The run exists, and the event is `IntentReceived`.
    #[error("the run already exists")]
    AlreadyStarted,
    /// The event has no transition from the state of the run.
    #[error("{event:?} has no transition from {phase}")]
    NoTransition {
        /// The name of the state of the run.
        phase: &'static str,
        /// The event.
        event: EventKind,
    },
    /// The event answers a command that the run does not wait for: unknown, already answered, or
    /// not sent.
    #[error("the run does not wait for command {0}")]
    UnexpectedCommand(CommandId),
    /// The result does not match the command it answers, such as the verdict of another gate.
    #[error("the result of command {0} does not match its request")]
    ResultMismatch(CommandId),
    /// The timer is not set: it was cleared, or it already fired.
    #[error("timer {0:?} is not set")]
    TimerNotSet(Timer),
    /// The comment claims the requester rule, but its author is not the requester of the run.
    #[error("{0} is not the requester of the run")]
    NotRequester(Login),
}
