// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The GitHub port of the loop: [`Ports::github`](crate::Ports::github).

use krixis_core::units::Timestamp;

use super::GitHubError;
use super::client::{GitHubClient, WriteRequest, Written};
use super::guard::WriteGuard;
use super::http::GitHubHttp;
use super::jwt::Signer;

/// Why [`NoGitHub`] fails every write.
pub const NO_GITHUB: &str = "this host has no GitHub App: it makes no GitHub write";

/// The GitHub writes of a run: one write, at the time of the clock of the run.
///
/// [`GitHubClient`] implements it, with its check point; the Worker wraps one in its own port,
/// and a host without a GitHub App passes [`NoGitHub`].
#[expect(
    async_fn_in_trait,
    reason = "no Send bound on purpose: the futures of worker::Fetch are not Send, and both hosts \
              await on one thread"
)]
pub trait GitHubWriter {
    /// Makes `request`, at `now`.
    ///
    /// # Errors
    ///
    /// Returns a [`GitHubError`] when the write is denied, cannot be made, or fails.
    async fn write(
        &self,
        request: &WriteRequest<'_>,
        now: Timestamp,
    ) -> Result<Written, GitHubError>;
}

impl<H: GitHubHttp, K: Signer, G: WriteGuard> GitHubWriter for GitHubClient<H, K, G> {
    async fn write(
        &self,
        request: &WriteRequest<'_>,
        now: Timestamp,
    ) -> Result<Written, GitHubError> {
        Self::write(self, request, now).await
    }
}

impl<W: GitHubWriter> GitHubWriter for &W {
    async fn write(
        &self,
        request: &WriteRequest<'_>,
        now: Timestamp,
    ) -> Result<Written, GitHubError> {
        (**self).write(request, now).await
    }
}

/// The GitHub port of a host without a GitHub App, such as the local runner (issue #23): every
/// write fails with [`GitHubError::NotConfigured`] and [`NO_GITHUB`], before any request.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoGitHub;

impl GitHubWriter for NoGitHub {
    async fn write(
        &self,
        _request: &WriteRequest<'_>,
        _now: Timestamp,
    ) -> Result<Written, GitHubError> {
        Err(GitHubError::NotConfigured(NO_GITHUB.into()))
    }
}
