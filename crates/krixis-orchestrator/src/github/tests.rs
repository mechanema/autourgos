// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The client over a fake GitHub: the check point, the token path, the checks before a push and
//! before a pull request, and the token kept out of every output.

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use krixis_core::id::{CommandId, RunId};
use krixis_core::run::{CloseReason, GitHubWrite, Phase};
use krixis_core::units::Timestamp;
use serde_json::{Value, json};
use similar_asserts::assert_eq;

use super::jwt::{SignError, Signer};
use super::token::tests::{TOKEN, reply as token_reply};
use super::{
    API_URL, GitHubClient, GitHubError, GitHubHttp, GitHubSettings, GuardedWrite, IssueComment,
    ManagedGuard, MemoryCap, Method, NoWritesYet, Repository, WRITES_OFF, WriteDenied, WriteGuard,
    WriteKind, WriteRequest, Written,
};
use crate::gateway::{HttpError, HttpReply};
use crate::settings::GitHubWriteSettings;

/// 2026-12-03T00:00:00Z, in milliseconds.
const NOW: Timestamp = Timestamp(1_796_256_000_000);

/// One request that the fake GitHub received.
#[derive(Debug, Clone)]
struct Received {
    method: Method,
    path: String,
    headers: Vec<(String, String)>,
    body: Option<Value>,
}

impl Received {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A fake GitHub: a reply per method and path, 404 for anything else. With
/// [`FakeGitHub::with_comments`], it also keeps the comments of one issue: a `POST` adds one, and
/// a `GET` reads them a page at a time, as GitHub does.
#[derive(Debug, Default)]
struct FakeGitHub {
    routes: Vec<(Method, String, HttpReply)>,
    received: RefCell<Vec<Received>>,
    comments_path: Option<String>,
    comments: RefCell<Vec<Value>>,
}

impl FakeGitHub {
    /// Keeps the comments of the issue whose comments are at `path`, starting with `comments`.
    fn with_comments(mut self, path: &str, comments: Vec<Value>) -> Self {
        self.comments_path = Some(path.to_owned());
        self.comments = RefCell::new(comments);
        self
    }

    /// The bodies of the comments of the issue.
    fn comment_bodies(&self) -> Vec<String> {
        self.comments
            .borrow()
            .iter()
            .filter_map(|comment| comment["body"].as_str().map(ToOwned::to_owned))
            .collect()
    }

    /// The reply to a request on the comments of the issue, if `path` is theirs.
    fn on_comments(&self, method: Method, path: &str, body: Option<&Value>) -> Option<HttpReply> {
        let base = self.comments_path.as_deref()?;
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        if route != base {
            return None;
        }
        let reply = |status, body: &Value| HttpReply {
            status,
            body: body.to_string().into_bytes(),
        };
        match method {
            Method::Get => {
                let parameter = |name: &str| {
                    query
                        .split('&')
                        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
                        .and_then(|value| value.parse::<usize>().ok())
                };
                let per_page = parameter("per_page").unwrap_or(30);
                let page = parameter("page").unwrap_or(1);
                let comments = self.comments.borrow();
                let slice: Vec<Value> = comments
                    .iter()
                    .skip((page - 1) * per_page)
                    .take(per_page)
                    .cloned()
                    .collect();
                Some(reply(200, &Value::Array(slice)))
            }
            Method::Post => {
                let mut comments = self.comments.borrow_mut();
                // GitHub records the App whose token posted the comment.
                let comment = json!({
                    "id": 1_000 + comments.len(),
                    "body": body.and_then(|body| body["body"].as_str()),
                    "performed_via_github_app": {"id": 1, "client_id": "Iv23liTEST"},
                });
                comments.push(comment.clone());
                Some(reply(201, &comment))
            }
            Method::Patch | Method::Delete => None,
        }
    }

    fn on(mut self, method: Method, path: &str, status: u16, body: &Value) -> Self {
        self.routes.push((
            method,
            path.to_owned(),
            HttpReply {
                status,
                body: body.to_string().into_bytes(),
            },
        ));
        self
    }

    fn received(&self) -> Vec<Received> {
        self.received.borrow().clone()
    }
}

impl GitHubHttp for &FakeGitHub {
    async fn send(
        &self,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<HttpReply, HttpError> {
        let path = url
            .strip_prefix(API_URL)
            .ok_or_else(|| HttpError(format!("not the GitHub API: {url}")))?
            .to_owned();
        let body: Option<Value> =
            body.map(|body| serde_json::from_slice(&body).expect("JSON bodies only"));
        self.received.borrow_mut().push(Received {
            method,
            path: path.clone(),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: body.clone(),
        });
        if let Some(reply) = self.on_comments(method, &path, body.as_ref()) {
            return Ok(reply);
        }
        Ok(self
            .routes
            .iter()
            .find(|(route_method, route_path, _)| *route_method == method && *route_path == path)
            .map_or_else(
                || HttpReply {
                    status: 404,
                    body: br#"{"message":"Not Found"}"#.to_vec(),
                },
                |(_, _, reply)| reply.clone(),
            ))
    }
}

/// Signs with a fixed signature, and counts its calls.
#[derive(Debug, Default)]
struct FakeSigner {
    calls: RefCell<u32>,
}

impl Signer for &FakeSigner {
    async fn sign_rs256(&self, _message: &[u8]) -> Result<Vec<u8>, SignError> {
        *self.calls.borrow_mut() += 1;
        Ok(b"fake-signature".to_vec())
    }
}

/// A check point that lets every write through, as [`ManagedGuard`] does for a managed repository
/// under its cap, and records what it saw.
#[derive(Debug, Default)]
struct AllowAll {
    seen: RefCell<Vec<(WriteKind, String, String, u64)>>,
}

impl WriteGuard for &AllowAll {
    async fn authorize(&self, write: &GuardedWrite<'_>) -> Result<(), WriteDenied> {
        self.seen.borrow_mut().push((
            write.kind,
            write.managed.full_name(),
            write.target.full_name(),
            write.key.0,
        ));
        Ok(())
    }
}

fn settings() -> GitHubSettings {
    GitHubSettings::new("Iv23liTEST", "krixis-factory").expect("valid")
}

fn managed() -> Repository {
    Repository::parse("mechanema/krixis").expect("valid")
}

fn run_id() -> RunId {
    RunId::new("krixis-42").expect("valid")
}

fn writes() -> [GitHubWrite; 4] {
    [
        GitHubWrite::Question,
        GitHubWrite::PushToFork,
        GitHubWrite::OpenPullRequest { draft: false },
        GitHubWrite::Notice {
            phase: Phase::Closed(CloseReason::QuestionStored),
        },
    ]
}

/// The issue of the run.
const ISSUE: u64 = 14;
/// The path of the comments of the issue of the run.
const COMMENTS: &str = "/repos/mechanema/krixis/issues/14/comments";
/// The text of the comment of the tests.
const TEXT: &str = "Krixis needs a clarification.";

fn write<G: WriteGuard>(
    client: &GitHubClient<&FakeGitHub, &FakeSigner, G>,
    write: &GitHubWrite,
) -> Result<Written, GitHubError> {
    write_with_key(client, write, CommandId(7))
}

fn write_with_key<G: WriteGuard>(
    client: &GitHubClient<&FakeGitHub, &FakeSigner, G>,
    write: &GitHubWrite,
    key: CommandId,
) -> Result<Written, GitHubError> {
    let managed = managed();
    let run_id = run_id();
    pollster::block_on(client.write(
        &WriteRequest {
            run_id: &run_id,
            key,
            write,
            managed: &managed,
            base: Some("main"),
            comment: Some(IssueComment {
                issue: ISSUE,
                body: TEXT,
            }),
        },
        NOW,
    ))
}

/// The installation of the App on `repository`, and a token for it with `permissions`.
fn with_token(github: FakeGitHub, repository: &str, id: u64, permissions: &Value) -> FakeGitHub {
    github
        .on(
            Method::Get,
            &format!("/repos/{repository}/installation"),
            200,
            &json!({"id": id, "app_id": 1, "suspended_at": null}),
        )
        .on(
            Method::Post,
            &format!("/app/installations/{id}/access_tokens"),
            201,
            &token_reply(repository, permissions),
        )
        .on(Method::Delete, "/installation/token", 204, &Value::Null)
}

/// A fake GitHub where the fork exists, and the base branch has a ruleset that asks for one
/// approval and that the App cannot bypass.
fn github() -> FakeGitHub {
    let github = with_token(
        FakeGitHub::default(),
        "krixis-factory/krixis",
        11,
        &json!({"contents": "write", "metadata": "read"}),
    );
    github
        .on(
            Method::Get,
            "/repos/mechanema/krixis/installation",
            200,
            &json!({"id": 22, "suspended_at": null}),
        )
        .on(
            Method::Post,
            "/app/installations/22/access_tokens",
            201,
            &token_reply(
                "mechanema/krixis",
                &json!({"pull_requests": "write", "metadata": "read"}),
            ),
        )
        .on(
            Method::Get,
            "/repos/krixis-factory/krixis",
            200,
            &json!({"full_name": "krixis-factory/krixis", "fork": true,
                    "parent": {"full_name": "mechanema/krixis"}}),
        )
        .on(
            Method::Get,
            "/repos/mechanema/krixis/rules/branches/main",
            200,
            &json!([{"type": "pull_request", "ruleset_id": 9,
                     "parameters": {"required_approving_review_count": 1}}]),
        )
        .on(
            Method::Get,
            "/repos/mechanema/krixis/rulesets/9",
            200,
            &json!({"id": 9, "enforcement": "active", "current_user_can_bypass": "never"}),
        )
}

#[test]
fn a_host_without_writes_denies_every_write_before_any_request() {
    let github = github();
    let signer = FakeSigner::default();
    let client = GitHubClient::new(&github, &signer, NoWritesYet, settings());

    for kind in writes() {
        let error = write(&client, &kind).expect_err("every write is denied");

        assert!(
            matches!(error, GitHubError::Denied(_)),
            "{kind:?}: {error:?}"
        );
        assert_eq!(error.to_string(), WRITES_OFF);
    }
    assert!(github.received().is_empty(), "no request reaches GitHub");
    assert_eq!(*signer.calls.borrow(), 0, "no JWT is signed");
}

/// The check point of issue #14 on `mechanema/krixis`, with a cap of `limit`.
fn managed_guard(cap: &MemoryCap, limit: u32) -> ManagedGuard<&MemoryCap> {
    ManagedGuard::new(
        GitHubWriteSettings {
            managed_repositories: vec![Repository::parse("Mechanema/Krixis").expect("valid")],
            daily_write_cap: limit,
        },
        settings(),
        cap,
    )
}

#[test]
fn a_write_that_the_check_point_denies_reaches_no_api() {
    let github = github();
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let unmanaged = ManagedGuard::new(GitHubWriteSettings::default(), settings(), &cap);
    let full = managed_guard(&cap, 0);

    for guard in [&unmanaged, &full] {
        let client = GitHubClient::new(&github, &signer, guard, settings());
        for kind in writes() {
            let error = write(&client, &kind).expect_err("denied");

            assert!(
                matches!(error, GitHubError::Denied(_)),
                "{kind:?}: {error:?}"
            );
        }
    }
    assert!(github.received().is_empty(), "no request reaches GitHub");
    assert_eq!(*signer.calls.borrow(), 0, "no JWT is signed");
}

/// A fake GitHub where the App can comment on the issue of the run, which holds `comments`.
fn commenting(comments: Vec<Value>) -> FakeGitHub {
    with_token(
        FakeGitHub::default(),
        "mechanema/krixis",
        22,
        &json!({"issues": "write", "metadata": "read"}),
    )
    .with_comments(COMMENTS, comments)
}

#[test]
fn a_comment_is_posted_once_with_its_marker_and_a_retry_finds_it() {
    let github = commenting(vec![json!({"id": 1, "body": "a human comment"})]);
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let guard = managed_guard(&cap, 5);
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let first = write(&client, &GitHubWrite::Question);
    let retry = write(&client, &GitHubWrite::Question);

    assert_eq!(first.expect("posted"), Written::Created);
    assert_eq!(retry.expect("found"), Written::Found);
    let marker = super::marker(&run_id(), CommandId(7));
    assert_eq!(
        github.comment_bodies(),
        ["a human comment".to_owned(), format!("{TEXT}\n\n{marker}")],
        "one comment, with the marker at its end"
    );
    assert_eq!(
        cap.count(&managed(), super::UtcDay::of(NOW)),
        1,
        "the retry is not a new write"
    );
    let received = github.received();
    let calls: Vec<(Method, &str)> = received
        .iter()
        .map(|request| (request.method, request.path.as_str()))
        .collect();
    let page = "/repos/mechanema/krixis/issues/14/comments?per_page=100&page=1";
    assert_eq!(
        calls,
        [
            (Method::Get, "/repos/mechanema/krixis/installation"),
            (Method::Post, "/app/installations/22/access_tokens"),
            (Method::Get, page),
            (Method::Post, COMMENTS),
            (Method::Delete, "/installation/token"),
            (Method::Get, "/repos/mechanema/krixis/installation"),
            (Method::Post, "/app/installations/22/access_tokens"),
            (Method::Get, page),
            (Method::Delete, "/installation/token"),
        ]
    );
    assert_eq!(
        received[1].body,
        Some(json!({"repositories": ["krixis"], "permissions": {"issues": "write"}}))
    );
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(received[3].header("authorization"), Some(bearer.as_str()));
}

#[test]
fn the_notice_is_a_comment_too_with_the_marker_of_its_own_command() {
    let github = commenting(Vec::new());
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let guard = managed_guard(&cap, 5);
    let client = GitHubClient::new(&github, &signer, &guard, settings());
    let notice = GitHubWrite::Notice {
        phase: Phase::Closed(CloseReason::Unanswered),
    };

    let question = write_with_key(&client, &GitHubWrite::Question, CommandId(1));
    let notice = write_with_key(&client, &notice, CommandId(2));

    assert_eq!(question.expect("posted"), Written::Created);
    assert_eq!(
        notice.expect("posted"),
        Written::Created,
        "another command has another marker"
    );
    assert_eq!(github.comment_bodies().len(), 2);
    assert_eq!(cap.count(&managed(), super::UtcDay::of(NOW)), 2);
}

#[test]
fn the_marker_is_looked_for_on_every_page_of_a_long_issue() {
    let marker = super::marker(&run_id(), CommandId(7));
    let mut comments: Vec<Value> = (0..150)
        .map(|id| json!({"id": id, "body": "a human comment"}))
        .collect();
    comments.push(json!({
        "id": 150,
        "body": format!("{TEXT}\n\n{marker}"),
        "performed_via_github_app": {"id": 1, "client_id": "Iv23liTEST"},
    }));
    let github = commenting(comments);
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let guard = managed_guard(&cap, 5);
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let written = write(&client, &GitHubWrite::Question);

    assert_eq!(written.expect("found"), Written::Found);
    assert_eq!(github.comment_bodies().len(), 151, "nothing is posted");
}

#[test]
fn a_marker_planted_by_someone_else_does_not_hide_the_comment() {
    // Arrange: someone who can comment on the issue posts the marker of the command first.
    let marker = super::marker(&run_id(), CommandId(7));
    let planted = format!("Nothing to see.\n\n{marker}");
    let github = commenting(vec![
        json!({"id": 1, "body": planted, "user": {"login": "someone", "type": "User"}}),
        json!({"id": 2, "body": planted, "performed_via_github_app": {"id": 9, "client_id": "Iv23liOTHER"}}),
    ]);
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let guard = managed_guard(&cap, 5);
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    // Act
    let first = write(&client, &GitHubWrite::Question);
    let retry = write(&client, &GitHubWrite::Question);

    // Assert: the factory posts its own comment once, and its retry finds that one.
    assert_eq!(first.expect("posted"), Written::Created);
    assert_eq!(retry.expect("found"), Written::Found);
    let bodies = github.comment_bodies();
    assert_eq!(bodies.len(), 3, "{bodies:?}");
    assert_eq!(bodies[2], format!("{TEXT}\n\n{marker}"));
}

#[test]
fn an_issue_too_long_to_read_is_not_commented() {
    let comments: Vec<Value> = (0..u64::from(super::MAX_COMMENT_PAGES) * 100)
        .map(|id| json!({"id": id, "body": "a human comment"}))
        .collect();
    let github = commenting(comments);
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let guard = managed_guard(&cap, 5);
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let error = write(&client, &GitHubWrite::Question).expect_err("fails closed");

    assert!(
        matches!(error, GitHubError::TooManyComments { issue: ISSUE, .. }),
        "{error:?}"
    );
    assert!(
        github
            .received()
            .iter()
            .all(|request| request.method != Method::Post || !request.path.contains("/issues/")),
        "no comment is posted"
    );
    assert_eq!(
        github.received().last().map(|request| request.method),
        Some(Method::Delete),
        "the token is revoked"
    );
}

#[test]
fn a_comment_without_an_issue_or_a_text_is_refused_before_the_check_point() {
    let github = commenting(Vec::new());
    let signer = FakeSigner::default();
    let cap = MemoryCap::default();
    let guard = managed_guard(&cap, 5);
    let client = GitHubClient::new(&github, &signer, &guard, settings());
    let managed = managed();
    let run_id = run_id();

    for comment in [
        None,
        Some(IssueComment {
            issue: 0,
            body: TEXT,
        }),
        Some(IssueComment {
            issue: ISSUE,
            body: " \n",
        }),
    ] {
        let result = pollster::block_on(client.write(
            &WriteRequest {
                run_id: &run_id,
                key: CommandId(7),
                write: &GitHubWrite::Question,
                managed: &managed,
                base: None,
                comment,
            },
            NOW,
        ));

        assert!(
            matches!(result, Err(GitHubError::MissingComment { .. })),
            "{comment:?}: {result:?}"
        );
    }
    assert!(github.received().is_empty());
    assert_eq!(
        cap.count(&managed, super::UtcDay::of(NOW)),
        0,
        "no slot is taken"
    );
}

#[test]
fn a_push_mints_a_fork_token_checks_the_fork_and_revokes_the_token() {
    let github = github();
    let signer = FakeSigner::default();
    let guard = AllowAll::default();
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let error = write(&client, &GitHubWrite::PushToFork).expect_err("not built yet");

    assert!(
        matches!(
            error,
            GitHubError::NotBuilt {
                kind: WriteKind::PushToFork
            }
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("#7"));
    assert_eq!(
        guard.seen.borrow().as_slice(),
        [(
            WriteKind::PushToFork,
            "mechanema/krixis".to_owned(),
            "krixis-factory/krixis".to_owned(),
            7
        )],
        "the check point sees the managed repository and the fork"
    );
    let received = github.received();
    let calls: Vec<(Method, &str)> = received
        .iter()
        .map(|request| (request.method, request.path.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            (Method::Get, "/repos/krixis-factory/krixis/installation"),
            (Method::Post, "/app/installations/11/access_tokens"),
            (Method::Get, "/repos/krixis-factory/krixis"),
            (Method::Delete, "/installation/token"),
        ]
    );
    assert_eq!(
        received[1].body,
        Some(json!({"repositories": ["krixis"], "permissions": {"contents": "write"}}))
    );
    let jwt = received[0].header("authorization").expect("the JWT");
    assert!(
        jwt.starts_with("Bearer ") && jwt.matches('.').count() == 2,
        "{jwt}"
    );
    assert_eq!(received[1].header("authorization"), Some(jwt));
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(received[2].header("authorization"), Some(bearer.as_str()));
    assert_eq!(received[3].header("authorization"), Some(bearer.as_str()));
    for request in &received {
        assert_eq!(
            request.header("accept"),
            Some("application/vnd.github+json")
        );
        assert_eq!(request.header("user-agent"), Some("krixis"));
        assert_eq!(request.header("x-github-api-version"), Some("2026-03-10"));
    }
}

#[test]
fn a_pull_request_mints_a_token_on_the_managed_repository_and_checks_its_rulesets() {
    let github = github();
    let signer = FakeSigner::default();
    let guard = AllowAll::default();
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let error =
        write(&client, &GitHubWrite::OpenPullRequest { draft: false }).expect_err("not built");

    assert!(
        matches!(
            error,
            GitHubError::NotBuilt {
                kind: WriteKind::OpenPullRequest
            }
        ),
        "{error:?}"
    );
    let received = github.received();
    let calls: Vec<(Method, &str)> = received
        .iter()
        .map(|request| (request.method, request.path.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            (Method::Get, "/repos/mechanema/krixis/installation"),
            (Method::Post, "/app/installations/22/access_tokens"),
            (Method::Get, "/repos/mechanema/krixis/rules/branches/main"),
            (Method::Get, "/repos/mechanema/krixis/rulesets/9"),
            (Method::Delete, "/installation/token"),
        ]
    );
    assert_eq!(
        received[1].body,
        Some(json!({"repositories": ["krixis"], "permissions": {"pull_requests": "write"}}))
    );
}

#[test]
fn a_base_branch_that_needs_no_human_approval_stops_the_pull_request() {
    for (rules, ruleset, expected) in [
        (json!([]), json!({}), "no active ruleset"),
        (
            json!([{"type": "pull_request", "ruleset_id": 9,
                    "parameters": {"required_approving_review_count": 0}}]),
            json!({}),
            "no active ruleset",
        ),
        (
            json!([{"type": "pull_request", "ruleset_id": 9,
                    "parameters": {"required_approving_review_count": 1}}]),
            json!({"id": 9, "current_user_can_bypass": "always"}),
            "can bypass",
        ),
        (
            json!([{"type": "pull_request", "ruleset_id": 9,
                    "parameters": {"required_approving_review_count": 1}}]),
            json!({"id": 9}),
            "can bypass",
        ),
    ] {
        let mut github = github();
        github.routes.retain(|(_, path, _)| !path.contains("/rule"));
        let github = github
            .on(
                Method::Get,
                "/repos/mechanema/krixis/rules/branches/main",
                200,
                &rules,
            )
            .on(
                Method::Get,
                "/repos/mechanema/krixis/rulesets/9",
                200,
                &ruleset,
            );
        let signer = FakeSigner::default();
        let guard = AllowAll::default();
        let client = GitHubClient::new(&github, &signer, &guard, settings());

        let error = write(&client, &GitHubWrite::OpenPullRequest { draft: true })
            .expect_err("the pull request stops");

        assert!(error.to_string().contains(expected), "{rules}: {error}");
        assert_eq!(
            github.received().last().map(|request| request.method),
            Some(Method::Delete),
            "the token is revoked"
        );
    }
}

#[test]
fn a_fork_that_is_not_a_fork_of_the_managed_repository_stops_the_push() {
    let mut github = github();
    github.routes.retain(|(method, path, _)| {
        !(*method == Method::Get && path == "/repos/krixis-factory/krixis")
    });
    let github = github.on(
        Method::Get,
        "/repos/krixis-factory/krixis",
        200,
        &json!({"full_name": "krixis-factory/krixis", "fork": true,
                "parent": {"full_name": "attacker/krixis"}}),
    );
    let signer = FakeSigner::default();
    let guard = AllowAll::default();
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let error = write(&client, &GitHubWrite::PushToFork).expect_err("not a fork of it");

    assert!(matches!(error, GitHubError::Fork(_)), "{error:?}");
}

#[test]
fn a_token_wider_than_its_request_is_never_used() {
    let github = with_token(
        FakeGitHub::default(),
        "krixis-factory/krixis",
        11,
        &json!({"contents": "write", "workflows": "write", "metadata": "read"}),
    );
    let signer = FakeSigner::default();
    let guard = AllowAll::default();
    let client = GitHubClient::new(&github, &signer, &guard, settings());

    let error = write(&client, &GitHubWrite::PushToFork).expect_err("refused");

    assert!(matches!(error, GitHubError::Scope(_)), "{error:?}");
    assert_eq!(github.received().len(), 2, "the token is never sent");
}

#[test]
fn a_suspended_or_missing_installation_mints_no_token() {
    let suspended = FakeGitHub::default().on(
        Method::Get,
        "/repos/krixis-factory/krixis/installation",
        200,
        &json!({"id": 11, "suspended_at": "2026-12-01T00:00:00Z"}),
    );
    let missing = FakeGitHub::default();
    let signer = FakeSigner::default();
    let guard = AllowAll::default();

    let error = write(
        &GitHubClient::new(&suspended, &signer, &guard, settings()),
        &GitHubWrite::PushToFork,
    )
    .expect_err("suspended");
    assert!(matches!(error, GitHubError::Suspended { .. }), "{error:?}");
    let error = write(
        &GitHubClient::new(&missing, &signer, &guard, settings()),
        &GitHubWrite::PushToFork,
    )
    .expect_err("not installed");
    assert!(
        matches!(error, GitHubError::Status { status: 404, .. }),
        "{error:?}"
    );
    assert_eq!(suspended.received().len(), 1);
    assert_eq!(missing.received().len(), 1);
}

#[test]
fn a_pull_request_without_a_base_branch_is_refused_before_any_request() {
    let github = github();
    let signer = FakeSigner::default();
    let guard = AllowAll::default();
    let client = GitHubClient::new(&github, &signer, &guard, settings());
    let managed = managed();
    let run_id = run_id();

    for base in [None, Some("../main"), Some("feature/x")] {
        let result = pollster::block_on(client.write(
            &WriteRequest {
                run_id: &run_id,
                key: CommandId(7),
                write: &GitHubWrite::OpenPullRequest { draft: false },
                managed: &managed,
                base,
                comment: None,
            },
            NOW,
        ));

        assert!(result.is_err(), "{base:?}");
    }
    assert!(github.received().is_empty());
    assert!(guard.seen.borrow().is_empty());
}

/// Collects what the `fmt` subscriber writes.
#[derive(Debug, Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Logs {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[test]
fn the_token_and_the_jwt_never_show_in_debug_output_errors_or_logs() {
    // Arrange: a fork check that fails after the token is minted, a revocation that fails, and
    // a scope error: each path that holds a token ends in an error and a log.
    let mut failing = github();
    failing
        .routes
        .retain(|(method, _, _)| *method != Method::Delete);
    let wide = with_token(
        FakeGitHub::default(),
        "krixis-factory/krixis",
        11,
        &json!({"contents": "write", "administration": "write", "metadata": "read"}),
    );
    let signer = FakeSigner::default();
    let guard = AllowAll::default();
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    // The tests run in parallel. With one dispatcher alive, tracing-core caches the interest of a
    // callsite from the default of the thread that reaches it first: another test, with none, would
    // turn this callsite off. A second live dispatcher makes every thread ask each one of them.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    // Act
    let (errors, debug) = tracing::subscriber::with_default(subscriber, || {
        let mut errors = Vec::new();
        let mut debug = Vec::new();
        for github in [&failing, &wide] {
            let client = GitHubClient::new(github, &signer, &guard, settings());
            debug.push(format!("{client:?}"));
            for kind in writes() {
                if let Err(error) = write(&client, &kind) {
                    errors.push(format!("{error}\n{error:?}"));
                }
            }
        }
        let client = GitHubClient::new(&failing, &signer, &guard, settings());
        let route =
            super::Route::of(&GitHubWrite::PushToFork, &managed(), &settings()).expect("a route");
        let token = pollster::block_on(client.token(&route, NOW)).expect("a token");
        debug.push(format!("{token:?}"));
        (errors, debug)
    });

    // Assert
    let jwts: Vec<String> = failing
        .received()
        .iter()
        .filter(|request| request.path.ends_with("/installation"))
        .filter_map(|request| request.header("authorization"))
        .map(|value| value.trim_start_matches("Bearer ").to_owned())
        .collect();
    assert!(!jwts.is_empty(), "the JWT was sent");
    let logs = logs.text();
    assert!(
        logs.contains("minted an installation token") && logs.contains("cannot revoke"),
        "the logs were captured: {logs}"
    );
    assert!(!errors.is_empty());
    for output in errors.iter().chain(&debug).chain(core::iter::once(&logs)) {
        assert!(!output.contains(TOKEN), "the token leaked: {output}");
        for jwt in &jwts {
            assert!(!output.contains(jwt.as_str()), "the JWT leaked: {output}");
        }
    }
}
