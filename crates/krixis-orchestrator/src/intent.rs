// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The part of `intent.json` that the loop reads.

use krixis_core::id::{Login, RunId};
use krixis_core::units::Timestamp;
use krixis_policy::Override;
use serde::{Deserialize, Serialize};

use crate::github::Repository;

/// What the loop reads of the intent of a run: the task of the agents and the scope of the change
/// (section 8 of the specification, "`intent.json`").
///
/// [`Start`](krixis_core::run::Start) carries the limits of the run, not its task: the queue
/// consumer (issue #20) hands both to [`Orchestrator::start`](crate::Orchestrator::start), which
/// stores the intent next to the state and writes it to R2 as `intent.json`. The full schema of
/// `intent.json` waits for `krixis-core` to own it.
///
/// The title and the body are untrusted: they reach the agents and the Decision Model as data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intent {
    /// The run identifier.
    pub run_id: RunId,
    /// The title of the issue.
    pub title: String,
    /// The body of the issue.
    pub body: String,
    /// The paths that the change may touch. An empty list denies every write (section 7, "Final
    /// Diff Gate").
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    /// The paths that the change must not touch, on top of the built-in list of `krixis-policy`.
    #[serde(default)]
    pub forbidden_paths: Vec<String>,
    /// The entries of the built-in forbidden list that a maintainer lifted for one path each.
    #[serde(default)]
    pub overrides: Vec<IntentOverride>,
    /// The managed repository of the run: the repository of its issue. The queue consumer (issue
    /// #20) fills it; a run without it fails each GitHub write with a clear error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<IntentRepository>,
    /// The issue of the run, which its comments go on. The queue consumer (issue #20) fills it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<IntentIssue>,
}

impl Intent {
    /// The task of the agents and of the triage gate: the title and the body of the issue.
    #[must_use]
    pub fn text(&self) -> String {
        format!("# {}\n\n{}", self.title, self.body)
    }

    /// The managed repository of the run, checked as GitHub names a repository.
    ///
    /// # Errors
    ///
    /// Returns why the repository cannot be resolved: the intent names none, or names one that
    /// is not a GitHub owner and repository name. Every GitHub write of the run then fails.
    pub fn managed_repository(&self) -> Result<Repository, String> {
        let repository = self.repository.as_ref().ok_or_else(|| {
            "the intent of the run names no repository: the queue consumer (issue #20) fills \
             `repository`"
                .to_owned()
        })?;
        Repository::new(&repository.owner, &repository.name)
            .map_err(|error| format!("cannot resolve the repository of the run: {error}"))
    }
}

/// The repository of `intent.json`: its owner and its name, as the webhook carries them. They are
/// checked when a write needs them ([`Intent::managed_repository`]), so that an intent with an
/// invalid repository still loads, and fails its writes with a clear error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentRepository {
    /// The owner: a user or an organization.
    pub owner: String,
    /// The name of the repository, without its owner.
    pub name: String,
}

/// The issue of `intent.json`. Its title and its body are [`Intent::title`] and [`Intent::body`]
/// until `krixis-core` owns the schema of `intent.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentIssue {
    /// The number of the issue in its repository.
    pub number: u64,
}

/// An override of `intent.json`: one entry of the built-in forbidden list lifted for one path, in
/// this run (section 7, "Forbidden Paths").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentOverride {
    /// The entry of the built-in list, exactly as written there.
    pub entry: String,
    /// The one path that the override lifts the entry for.
    pub path: String,
    /// The maintainer who set it.
    pub maintainer: Login,
    /// When the maintainer set it.
    pub at: Timestamp,
}

impl From<&IntentOverride> for Override {
    fn from(lift: &IntentOverride) -> Self {
        Self {
            entry: lift.entry.clone(),
            path: lift.path.clone(),
            maintainer: lift.maintainer.clone(),
            at: lift.at,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{Intent, IntentIssue, IntentRepository};

    fn intent(extra: &serde_json::Value) -> Intent {
        let mut value = json!({"run_id": "krixis-42", "title": "Fix", "body": "the parser"});
        if let (Some(object), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            object.extend(extra.clone());
        }
        serde_json::from_value(value).expect("the intent should parse")
    }

    #[test]
    fn an_intent_without_a_repository_or_an_issue_still_parses() {
        let intent = intent(&json!({}));

        assert_eq!(intent.repository, None);
        assert_eq!(intent.issue, None);
        let error = intent.managed_repository().expect_err("no repository");
        assert!(error.contains("#20"), "{error}");
        let json = serde_json::to_value(&intent).expect("serializes");
        assert!(json.get("repository").is_none() && json.get("issue").is_none());
    }

    #[test]
    fn the_repository_and_the_issue_read_as_intent_json_names_them() {
        let intent = intent(&json!({
            "repository": {"owner": "Mechanema", "name": "krixis"},
            "issue": {"number": 14},
        }));

        assert_eq!(
            intent.repository,
            Some(IntentRepository {
                owner: "Mechanema".to_owned(),
                name: "krixis".to_owned(),
            })
        );
        assert_eq!(intent.issue, Some(IntentIssue { number: 14 }));
        assert_eq!(
            intent
                .managed_repository()
                .expect("a repository")
                .full_name(),
            "Mechanema/krixis"
        );
    }

    #[test]
    fn a_repository_that_cannot_be_resolved_loads_and_fails_its_writes() {
        let intent = intent(&json!({"repository": {"owner": "mechanema", "name": "../x"}}));

        let error = intent.managed_repository().expect_err("invalid");

        assert!(
            error.starts_with("cannot resolve the repository"),
            "{error}"
        );
    }
}
