// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The part of `intent.json` that the loop reads.

use krixis_core::id::{Login, RunId};
use krixis_core::units::Timestamp;
use krixis_policy::Override;
use serde::{Deserialize, Serialize};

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
}

impl Intent {
    /// The task of the agents and of the triage gate: the title and the body of the issue.
    #[must_use]
    pub fn text(&self) -> String {
        format!("# {}\n\n{}", self.title, self.body)
    }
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
