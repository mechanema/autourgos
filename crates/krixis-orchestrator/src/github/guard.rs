// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The single check point of every GitHub write, before any token is minted.
//!
//! Issue #14 fills it: the target against `managed_repositories`, ignoring case, a target that
//! cannot be resolved refused, an empty list denying every write, and the daily write cap per
//! repository, kept in a Durable Object. Until then [`NoWritesYet`] denies every write.

use alloc::string::String;

use krixis_core::id::{CommandId, RunId};
use krixis_core::run::GitHubWrite;

use super::repository::Repository;

/// Why every write fails until issues #14 and #7 are built.
pub const WRITES_OFF: &str = "GitHub writes are off until issue #14 builds the managed_repositories \
                              check and the daily write cap, and issue #7 the commit through the \
                              Git Data API";

/// The kind of a GitHub write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WriteKind {
    /// The question of a `clarify` outcome, as a comment on the issue.
    Question,
    /// The commit and the branch of the final patch, on the fork.
    PushToFork,
    /// The pull request from the fork to the managed repository.
    OpenPullRequest,
    /// The comment that says why the run ended in `Escalated` or `Closed`.
    Notice,
}

impl From<&GitHubWrite> for WriteKind {
    fn from(write: &GitHubWrite) -> Self {
        match write {
            GitHubWrite::Question => Self::Question,
            GitHubWrite::PushToFork => Self::PushToFork,
            GitHubWrite::OpenPullRequest { .. } => Self::OpenPullRequest,
            GitHubWrite::Notice { .. } => Self::Notice,
        }
    }
}

/// A write that asks to pass the check point.
#[derive(Debug, Clone, Copy)]
pub struct GuardedWrite<'a> {
    /// The run.
    pub run_id: &'a RunId,
    /// The idempotency key of the command: a retry keeps it.
    pub key: CommandId,
    /// The kind of write.
    pub kind: WriteKind,
    /// The managed repository of the run. Every write is checked against it, a push to the fork
    /// included: the fork derives from it.
    pub managed: &'a Repository,
    /// The repository that the token reaches: the managed repository, or its fork for
    /// [`WriteKind::PushToFork`].
    pub target: &'a Repository,
}

/// A write that the check point denied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct WriteDenied(pub String);

/// The check point of every GitHub write. The client calls it once per write, after routing and
/// before any HTTP request: a denied write mints no token and reaches no API.
#[expect(
    async_fn_in_trait,
    reason = "no Send bound on purpose: the daily cap of #14 lives in a Durable Object, whose \
              futures are not Send"
)]
pub trait WriteGuard {
    /// Allows `write`, or says why not.
    ///
    /// # Errors
    ///
    /// Returns a [`WriteDenied`] when the write must not happen.
    async fn authorize(&self, write: &GuardedWrite<'_>) -> Result<(), WriteDenied>;
}

/// The check point until issue #14: it denies every write, with [`WRITES_OFF`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoWritesYet;

impl WriteGuard for NoWritesYet {
    async fn authorize(&self, _write: &GuardedWrite<'_>) -> Result<(), WriteDenied> {
        Err(WriteDenied(WRITES_OFF.into()))
    }
}
