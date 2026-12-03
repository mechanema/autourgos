// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Paths, patterns and overrides built for the tests.

use krixis_core::id::Login;
use krixis_core::units::Timestamp;
use krixis_policy::{BUILT_IN_FORBIDDEN_PATHS, FORBIDDEN_CASE, Override, Pattern, RepoPath};

/// The normalized path `value`.
pub(crate) fn path(value: &str) -> RepoPath {
    RepoPath::new(value).expect("the path should normalize")
}

/// The pattern `value`.
pub(crate) fn pattern(value: &str) -> Pattern {
    Pattern::new(value).expect("the pattern should parse")
}

/// An override by `maintainer` at time 1000 of `entry` for `path`.
pub(crate) fn lift(entry: &str, path: &str) -> Override {
    Override {
        entry: entry.into(),
        path: path.into(),
        maintainer: Login::new("maintainer"),
        at: Timestamp(1_000),
    }
}

/// The entries of the built-in list that match `value`, in their order.
pub(crate) fn matching_entries(value: &str) -> Vec<&'static str> {
    let value = path(value);
    BUILT_IN_FORBIDDEN_PATHS
        .into_iter()
        .filter(|entry| pattern(entry).matches(&value, FORBIDDEN_CASE))
        .collect()
}
