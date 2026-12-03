// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The one GitHub client of the control plane: every write goes through [`GitHubClient::write`].

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use krixis_core::id::{CommandId, RunId};
use krixis_core::run::GitHubWrite;
use krixis_core::units::Timestamp;

use super::guard::{GuardedWrite, WriteGuard, WriteKind};
use super::http::{GitHubHttp, Method};
use super::jwt::{Signer, app_jwt};
use super::repository::{Repository, check_branch};
use super::route::{Route, check_fork};
use super::rules::{approval_rulesets, cannot_bypass};
use super::settings::GitHubSettings;
use super::token::{InstallationToken, TokenRequest, token_from_reply};
use super::{API_URL, API_VERSION, GitHubError, MEDIA_TYPE, USER_AGENT};
use crate::gateway::HttpReply;

/// How many bytes of an error reply an error keeps.
const PREVIEW_LIMIT: usize = 512;

/// One write that the run asks for.
#[derive(Debug, Clone, Copy)]
pub struct WriteRequest<'a> {
    /// The run.
    pub run_id: &'a RunId,
    /// The idempotency key of the command, which a retry keeps. The writes of issues #7 and #14
    /// derive what they look up on a retry from it and from the run: see
    /// [`marker`](super::marker) and [`branch`](super::branch).
    pub key: CommandId,
    /// The write.
    pub write: &'a GitHubWrite,
    /// The managed repository of the run, from its intent (issue #20).
    pub managed: &'a Repository,
    /// The branch of the managed repository that the pull request targets, for
    /// [`GitHubWrite::OpenPullRequest`].
    pub base: Option<&'a str>,
}

/// What a write did. A retry of a write that already happened finds it instead of writing it
/// twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Written {
    /// The write happened now.
    Created,
    /// The write had happened: a retry found it.
    Found,
}

/// The GitHub client of the run: the App JWT, the installation tokens, and the check point of
/// every write.
///
/// - `H` sends the HTTP requests: `worker::Fetch` in the Worker.
/// - `K` signs the App JWT with the private key of the App: Web Crypto in the Worker.
/// - `G` is the check point of every write: [`NoWritesYet`](super::NoWritesYet) until issue #14.
pub struct GitHubClient<H, K, G> {
    http: H,
    signer: K,
    guard: G,
    settings: GitHubSettings,
}

impl<H, K, G> fmt::Debug for GitHubClient<H, K, G> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GitHubClient")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl<H: GitHubHttp, K: Signer, G: WriteGuard> GitHubClient<H, K, G> {
    /// The client of the App of `settings`.
    #[must_use]
    pub const fn new(http: H, signer: K, guard: G, settings: GitHubSettings) -> Self {
        Self {
            http,
            signer,
            guard,
            settings,
        }
    }

    /// The settings of the client.
    #[must_use]
    pub const fn settings(&self) -> &GitHubSettings {
        &self.settings
    }

    /// Makes one write, at `now`.
    ///
    /// In order: route the write, which fixes the one repository and the permissions of its token
    /// ([`Route`]); pass the check point, before any HTTP request; mint the token; check the fork
    /// before a push, and the rulesets of the base branch before a pull request; then write. The
    /// writes themselves are not built: issue #7 builds the commit and the pull request, issue
    /// #14 the comments. Until then the check point denies every write.
    ///
    /// # Errors
    ///
    /// Returns a [`GitHubError`]: [`GitHubError::Denied`] from the check point, whose message
    /// names issues #14 and #7 until they are built.
    pub async fn write(
        &self,
        request: &WriteRequest<'_>,
        now: Timestamp,
    ) -> Result<Written, GitHubError> {
        let route = Route::of(request.write, request.managed, &self.settings)?;
        let base = match (route.kind, request.base) {
            (WriteKind::OpenPullRequest, None) => return Err(GitHubError::MissingBase),
            (_, base) => base,
        };
        if let Some(base) = base {
            check_branch(base).map_err(|error| GitHubError::Route(error.into()))?;
        }
        self.guard
            .authorize(&GuardedWrite {
                run_id: request.run_id,
                key: request.key,
                kind: route.kind,
                managed: &route.managed,
                target: &route.target,
            })
            .await?;
        let token = self.token(&route, now).await?;
        let checked = match (route.kind, base) {
            (WriteKind::PushToFork, _) => self.check_fork(&token, &route.managed, now).await,
            (WriteKind::OpenPullRequest, Some(base)) => {
                self.require_human_approval(&token, base, now).await
            }
            _ => Ok(()),
        };
        // The write itself goes here: issue #7 for `PushToFork` and `OpenPullRequest`, issue #14
        // for `Question` and `Notice`.
        let error = checked
            .err()
            .unwrap_or(GitHubError::NotBuilt { kind: route.kind });
        self.revoke(&token).await;
        Err(error)
    }

    /// An installation token for `route`: the one repository it reaches, and its permissions.
    ///
    /// Signs an App JWT, looks up the installation of the repository, then asks for the token.
    /// Every token is minted for one write and lives in memory only. Not public: a token is minted
    /// only by [`write`](Self::write), after the check point, for a route of [`Route::of`].
    ///
    /// # Errors
    ///
    /// Returns a [`GitHubError`] when the JWT cannot be signed, the App has no active
    /// installation on the repository, or the token reaches more or less than `route` asks for.
    pub(super) async fn token(
        &self,
        route: &Route,
        now: Timestamp,
    ) -> Result<InstallationToken, GitHubError> {
        let jwt = app_jwt(&self.signer, self.settings.app_client_id(), now)
            .await
            .map_err(GitHubError::Sign)?;
        let authorization = jwt.authorization();
        let installation = self.installation(&authorization, &route.target).await?;
        let body = serde_json::to_vec(&TokenRequest {
            repositories: [route.target.name()],
            permissions: route.permissions,
        })
        .map_err(|error| GitHubError::Encode {
            what: "the token request",
            detail: error.to_string(),
        })?;
        let what = "the installation token request";
        let reply = self
            .send(
                Method::Post,
                &format!("/app/installations/{installation}/access_tokens"),
                &authorization,
                Some(body),
                what,
            )
            .await?;
        let reply = expect_status(reply, 201, what)?;
        let token = token_from_reply(&reply.body, &route.target, route.permissions, now)?;
        tracing::info!(
            repository = %route.target,
            permissions = ?route.permissions,
            kind = ?route.kind,
            "minted an installation token for one write"
        );
        Ok(token)
    }

    /// The id of the installation of the App on `repository`, with the App JWT.
    async fn installation(
        &self,
        authorization: &str,
        repository: &Repository,
    ) -> Result<u64, GitHubError> {
        #[derive(serde::Deserialize)]
        struct Installation {
            id: u64,
            #[serde(default)]
            suspended_at: Option<String>,
        }

        let what = "the installation lookup";
        let path = format!("{}/installation", repository.api_path());
        let reply = self
            .send(Method::Get, &path, authorization, None, what)
            .await?;
        let reply = expect_status(reply, 200, what)?;
        let installation: Installation =
            serde_json::from_slice(&reply.body).map_err(|error| GitHubError::Decode {
                what,
                detail: error.to_string(),
            })?;
        if installation.suspended_at.is_some() {
            return Err(GitHubError::Suspended {
                repository: repository.clone(),
            });
        }
        Ok(installation.id)
    }

    /// Checks, with the token of the fork, that its repository is a fork of `managed`. The operator
    /// creates the fork; the client never trusts the name alone.
    ///
    /// # Errors
    ///
    /// Returns a [`GitHubError`] when the token is not usable, the request fails, or the repository
    /// is not a fork of `managed`.
    pub(super) async fn check_fork(
        &self,
        token: &InstallationToken,
        managed: &Repository,
        now: Timestamp,
    ) -> Result<(), GitHubError> {
        let authorization = usable(token, now)?;
        let what = "the fork lookup";
        let fork = token.repository();
        let reply = self
            .send(Method::Get, &fork.api_path(), &authorization, None, what)
            .await?;
        let reply = expect_status(reply, 200, what)?;
        check_fork(&reply.body, fork, managed)?;
        Ok(())
    }

    /// Checks, with the token of the managed repository, that `base` requires a human approval
    /// that the App can neither give nor bypass: an active ruleset with a `pull_request` rule that
    /// asks for at least one approval, and that the App cannot bypass.
    ///
    /// # Errors
    ///
    /// Returns [`GitHubError::NoApprovalRule`] when no active ruleset requires an approval, and
    /// [`GitHubError::AppCanBypass`] when the App can bypass each one that does.
    pub(super) async fn require_human_approval(
        &self,
        token: &InstallationToken,
        base: &str,
        now: Timestamp,
    ) -> Result<(), GitHubError> {
        check_branch(base).map_err(|error| GitHubError::Route(error.into()))?;
        let authorization = usable(token, now)?;
        let repository = token.repository();
        let what = "the rules of the base branch";
        let path = format!("{}/rules/branches/{base}", repository.api_path());
        let reply = self
            .send(Method::Get, &path, &authorization, None, what)
            .await?;
        let reply = expect_status(reply, 200, what)?;
        let ids = approval_rulesets(&reply.body).map_err(|error| GitHubError::Decode {
            what,
            detail: error.to_string(),
        })?;
        if ids.is_empty() {
            return Err(GitHubError::NoApprovalRule {
                repository: repository.clone(),
                base: base.into(),
            });
        }
        let what = "a ruleset of the base branch";
        for id in ids {
            let path = format!("{}/rulesets/{id}", repository.api_path());
            let reply = self
                .send(Method::Get, &path, &authorization, None, what)
                .await?;
            let reply = expect_status(reply, 200, what)?;
            let blocks = cannot_bypass(&reply.body).map_err(|error| GitHubError::Decode {
                what,
                detail: error.to_string(),
            })?;
            if blocks {
                return Ok(());
            }
        }
        Err(GitHubError::AppCanBypass {
            repository: repository.clone(),
            base: base.into(),
        })
    }

    /// Revokes `token` once its write is over, so that it does not outlive the write. A failure
    /// is logged and ignored: the token expires within the hour anyway.
    pub(super) async fn revoke(&self, token: &InstallationToken) {
        let what = "the token revocation";
        let result = self
            .send(
                Method::Delete,
                "/installation/token",
                &token.authorization(),
                None,
                what,
            )
            .await
            .and_then(|reply| expect_status(reply, 204, what));
        if let Err(error) = result {
            tracing::warn!(repository = %token.repository(), %error, "cannot revoke an installation token");
        }
    }

    /// Sends one request to the API, with the headers that GitHub requires.
    async fn send(
        &self,
        method: Method,
        path: &str,
        authorization: &str,
        body: Option<Vec<u8>>,
        what: &'static str,
    ) -> Result<HttpReply, GitHubError> {
        let url = format!("{API_URL}{path}");
        let mut headers = Vec::from([
            ("accept", MEDIA_TYPE),
            ("authorization", authorization),
            ("user-agent", USER_AGENT),
            ("x-github-api-version", API_VERSION),
        ]);
        if body.is_some() {
            headers.push(("content-type", "application/json"));
        }
        self.http
            .send(method, &url, &headers, body)
            .await
            .map_err(|source| GitHubError::Unreachable { what, source })
    }
}

/// The `Authorization` header of `token`, if the client may still use it at `now`.
fn usable(token: &InstallationToken, now: Timestamp) -> Result<String, GitHubError> {
    if token.is_usable(now) {
        Ok(token.authorization())
    } else {
        Err(GitHubError::Expired {
            repository: token.repository().clone(),
        })
    }
}

/// `reply` if its status is `status`, or an error that keeps the first bytes of its body.
fn expect_status(
    reply: HttpReply,
    status: u16,
    what: &'static str,
) -> Result<HttpReply, GitHubError> {
    if reply.status == status {
        return Ok(reply);
    }
    let end = reply.body.len().min(PREVIEW_LIMIT);
    Err(GitHubError::Status {
        what,
        status: reply.status,
        preview: String::from_utf8_lossy(&reply.body[..end]).into_owned(),
    })
}
