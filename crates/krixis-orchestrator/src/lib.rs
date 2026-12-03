// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Run orchestrator of Krixis: the loop that drives the run state machine and the agent loop.
//!
//! The run's Durable Object (ADR-0001) and the local runner (issue #23) share this loop. It holds no
//! I/O of its own: each side brings the ports of [`Ports`] — storage, model client, sandbox, decider,
//! artifact store, clock and GitHub — and the crate depends on no `worker` crate.
//!
//! # The loop
//!
//! Section 4 of the specification, "Run Orchestrator". Each event goes through
//! [`Orchestrator::start`] (the intent), [`Orchestrator::deliver`] (the other events of the queue
//! consumer) or [`Orchestrator::wake`] (the alarm):
//!
//! 1. Load the state. Drop the event if its id was already applied.
//! 2. Run the transition of `krixis-core`.
//! 3. Store, in one [`RunStore::commit`]: the new state, the event id, the pending commands, the
//!    agent conversations ([`krixis_agent::Conversation`]) that the event changed, the loop's own
//!    [`RunContext`] and the changes to the schedule table.
//! 4. Run the commands, one at a time, from [`Orchestrator::wake`] only, and feed each result back as
//!    an event, through steps 1 to 3.
//!
//! The events that the loop makes itself carry a deterministic id: `command-<id>-<attempt>` for the
//! outcome of one attempt of a command, `timer-<timer>-<due>` for a timer row. An outcome that comes
//! twice is dropped like any other event.
//!
//! # Timers and the alarm
//!
//! Every timer is a row of the schedule table: the timers of the state machine
//! ([`Slot::Timer`], from `SetTimer` and `ClearTimer`), and one row of the loop, [`Slot::Wake`],
//! due when a command waits to run or a sandbox job waits to be polled. The single alarm of the
//! Durable Object is set to the earliest row: [`Orchestrator::next_alarm`].
//!
//! # The crash window
//!
//! The object can be evicted after a command ran and before its result was stored. Before it runs
//! an attempt, the loop stores a started marker ([`Started`]) for it: the Durable Object records the
//! work as in flight (section 4). Only [`Orchestrator::wake`] runs commands, and the host runs one
//! wake at a time, so a started attempt with no stored result at the start of a wake was left by a
//! wake that did not finish. It is never run again blindly:
//!
//! | Command                                                  | On resume                                               |
//! | -------------------------------------------------------- | ------------------------------------------------------- |
//! | `CallSandbox`, a command (tool or gate)                  | The job is looked up by its job id, `cmd-<command id>`. |
//! | `CallSandbox`, a file read or write, diff, secret scan   | Run again: idempotent, and the workspace is unchanged.  |
//! | `WriteArtifact`                                          | Run again: R2 keys are written once, same content.      |
//! | `CallModel`, `CallDecider`, `WriteGitHub`                | Fed back as `CommandFailed`, with no cost.              |
//!
//! `CommandFailed` lets the retry rule of the state machine decide: a new attempt after a delay, or
//! `Escalated` when the retries run out. The state machine charges the estimate of a call that
//! reports no cost.
//!
//! So the loop never runs one attempt of a command twice, and only the retry rule of the state
//! machine sends a command again. A retry keeps the idempotency key of the command, its
//! [`CommandId`]: the job id of a sandbox command derives from it, so a retry finds the job that an
//! earlier attempt started instead of running the command twice.
//!
//! # Tool calls
//!
//! [`RunPolicy`] adapts `krixis-policy` to [`krixis_agent::PolicyCheck`]: the path checks of issue
//! #11 and the command allowlist of issue #12. A denied call never reaches the sandbox. A call that
//! the allowlist marks for review goes to the tool watchdog first. The final diff gate of issue #10
//! checks the patch of each `Coding` iteration: [`final_diff::final_diff`].
//!
//! # The secret scan
//!
//! The `SecretScan` hard gate of issue #9 runs no argv of the settings. The loop sends the patch of
//! the iteration, as stored in R2, to the sandbox agent, which runs gitleaks with an argv and a
//! configuration fixed in its image, on the lines that the patch adds. The scan and the final diff
//! gate read the same bytes, which the pull request will carry.
//!
//! # GitHub writes
//!
//! `WriteGitHub` posts the question and the notice on the issue of the run through
//! [`Ports::github`], behind the check point of issue #14: `managed_repositories` and the daily
//! write cap of [`Settings::github`]. Each comment is fixed text with the hidden marker of its
//! command, so a retry finds the comment of an earlier attempt. The repository and the issue of
//! the run come from its intent, which the queue consumer fills (issue #20): a run without them
//! fails its writes with a clear error.
//!
//! # What is not built yet
//!
//! - The commit to the fork and the pull request (issue #7): `WriteGitHub` fails them with
//!   `CommandFailed` and an error that names issue #7, before any GitHub call.
//! - The context strategy of issue #22: tool outputs are cut at [`Settings::output_limit`].
//!
//! Target: Wasm (`wasm32-unknown-unknown`) and native.
//!
//! [`CommandId`]: krixis_core::id::CommandId

extern crate alloc;

mod comments;
mod context;
mod error;
mod execute;
pub mod final_diff;
pub mod gateway;
pub mod github;
mod intent;
pub mod layout;
mod orchestrator;
mod policy;
mod ports;
mod settings;
mod store;

#[cfg(test)]
mod tests;

pub use context::{CommandError, Finding, RunContext, SandboxBaseline};
pub use error::LoopError;
pub use intent::{Intent, IntentIssue, IntentOverride, IntentRepository};
pub use orchestrator::{Orchestrator, Ports, Report};
pub use policy::{Checked, RunPolicy};
pub use ports::{ArtifactError, ArtifactStore, Clock, Sandbox, SandboxError, Stored};
pub use settings::{
    DEFAULT_DAILY_WRITE_CAP, GitHubWriteSettings, HardGateCommands, Rubrics, SandboxSettings,
    Settings,
};
pub use store::{
    Attempt, Commit, Dispatch, MemoryStore, Row, RunStore, ScheduleChange, Slot, Snapshot, Started,
    StoreError, agent_name,
};
