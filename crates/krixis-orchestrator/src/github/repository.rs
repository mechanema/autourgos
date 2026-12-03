// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! A GitHub repository, `owner/name`, checked before it goes into a URL path.

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use core::fmt;

use serde::{Deserialize, Serialize};

/// The longest owner login that GitHub accepts.
const MAX_OWNER: usize = 39;
/// The longest repository name that GitHub accepts.
const MAX_NAME: usize = 100;
/// The longest base branch name that the client accepts.
const MAX_BRANCH: usize = 255;

/// A repository name or an owner that the client refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RepositoryError {
    /// The value is not `owner/name`.
    #[error("a repository is written `owner/name`, got {0:?}")]
    Form(String),
    /// The owner is not a GitHub login: 1 to 39 ASCII letters, digits or `-`, with no `-` at
    /// either end.
    #[error("{0:?} is not a GitHub owner")]
    Owner(String),
    /// The name is not a repository name: 1 to 100 ASCII letters, digits, `.`, `-` or `_`, and
    /// not `.` or `..`.
    #[error("{0:?} is not a repository name")]
    Name(String),
    /// The branch is not one that the client puts in a URL path: 1 to 255 ASCII letters, digits,
    /// `.`, `-` or `_`, with no `..`. A branch with `/` is refused until a test against GitHub
    /// confirms how a path parameter carries it.
    #[error("{0:?} is not a branch name that the client accepts")]
    Branch(String),
}

/// A repository on GitHub. The owner and the name are checked, so they are safe in a URL path.
///
/// GitHub compares owners and names without case: [`Repository::same_as`] does too, and so must
/// every check against `managed_repositories` (issue #14).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Repository {
    owner: String,
    name: String,
}

impl Repository {
    /// The repository `name` of `owner`.
    ///
    /// # Errors
    ///
    /// Returns a [`RepositoryError`] when the owner or the name is not one that GitHub accepts.
    pub fn new(owner: &str, name: &str) -> Result<Self, RepositoryError> {
        check_owner(owner)?;
        let valid = !name.is_empty()
            && name.len() <= MAX_NAME
            && name != "."
            && name != ".."
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
        if !valid {
            return Err(RepositoryError::Name(name.to_owned()));
        }
        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    /// Reads `owner/name`.
    ///
    /// # Errors
    ///
    /// Returns a [`RepositoryError`] when `value` is not `owner/name`, or either part is invalid.
    pub fn parse(value: &str) -> Result<Self, RepositoryError> {
        let (owner, name) = value
            .split_once('/')
            .ok_or_else(|| RepositoryError::Form(value.to_owned()))?;
        Self::new(owner, name)
    }

    /// The owner: a user or an organization.
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The name of the repository, without its owner.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `owner/name`.
    #[must_use]
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// `owner/name` in lowercase: one name for the repository, whatever the case it is written
    /// in. The daily write cap names its ledger with it (issue #14). Owners and names are ASCII,
    /// so lowercasing ASCII is enough.
    #[must_use]
    pub fn normalized(&self) -> String {
        self.full_name().to_ascii_lowercase()
    }

    /// Whether `other` is the same repository, ignoring case as GitHub does.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        self.owner.eq_ignore_ascii_case(&other.owner) && self.name.eq_ignore_ascii_case(&other.name)
    }

    /// Whether `full_name`, as GitHub returns it, names this repository, ignoring case.
    #[must_use]
    pub fn is_named(&self, full_name: &str) -> bool {
        full_name.split_once('/').is_some_and(|(owner, name)| {
            self.owner.eq_ignore_ascii_case(owner) && self.name.eq_ignore_ascii_case(name)
        })
    }

    /// The path of the repository in the REST API: `/repos/{owner}/{name}`.
    pub(crate) fn api_path(&self) -> String {
        format!("/repos/{}/{}", self.owner, self.name)
    }
}

impl fmt::Display for Repository {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}/{}", self.owner, self.name)
    }
}

impl fmt::Debug for Repository {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Repository({}/{})", self.owner, self.name)
    }
}

impl TryFrom<String> for Repository {
    type Error = RepositoryError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<Repository> for String {
    fn from(repository: Repository) -> Self {
        repository.full_name()
    }
}

/// Checks a GitHub login: an owner of repositories.
///
/// # Errors
///
/// Returns [`RepositoryError::Owner`] when `owner` is not 1 to 39 ASCII letters, digits or `-`,
/// with no `-` at either end.
pub fn check_owner(owner: &str) -> Result<(), RepositoryError> {
    let valid = !owner.is_empty()
        && owner.len() <= MAX_OWNER
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(RepositoryError::Owner(owner.to_owned()))
    }
}

/// Checks a branch name that goes into a URL path, such as the base branch of a pull request.
///
/// # Errors
///
/// Returns [`RepositoryError::Branch`] when `branch` holds anything but ASCII letters, digits,
/// `.`, `-` or `_`, holds `..`, starts with `-` or `.`, or is longer than 255 bytes.
pub fn check_branch(branch: &str) -> Result<(), RepositoryError> {
    let valid = !branch.is_empty()
        && branch.len() <= MAX_BRANCH
        && !branch.starts_with(['-', '.'])
        && !branch.contains("..")
        && branch
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
    if valid {
        Ok(())
    } else {
        Err(RepositoryError::Branch(branch.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{Repository, RepositoryError, check_branch};

    #[test]
    fn a_repository_reads_owner_slash_name() {
        let repository = Repository::parse("mechanema/krixis").expect("a valid repository");

        assert_eq!(repository.owner(), "mechanema");
        assert_eq!(repository.name(), "krixis");
        assert_eq!(repository.full_name(), "mechanema/krixis");
        assert_eq!(repository.api_path(), "/repos/mechanema/krixis");
    }

    #[test]
    fn repositories_compare_without_case() {
        let lower = Repository::parse("mechanema/krixis").expect("valid");
        let upper = Repository::parse("Mechanema/Krixis").expect("valid");

        assert!(lower.same_as(&upper));
        assert_eq!(upper.normalized(), "mechanema/krixis");
        assert_eq!(upper.normalized(), lower.normalized());
        assert!(lower.is_named("MECHANEMA/KRIXIS"));
        assert!(!lower.is_named("mechanema/krixis-fork"));
        assert!(!lower.is_named("mechanema"));
    }

    #[test]
    fn values_that_could_change_a_url_path_are_refused() {
        for value in [
            "mechanema",
            "/krixis",
            "mechanema/",
            "mechanema/krixis/issues",
            "mechanema/..",
            "mechanema/.",
            "-mechanema/krixis",
            "mechanema-/krixis",
            "mech anema/krixis",
            "mechanema/kri xis",
            "mechanema/krixis?x=1",
            "mechanema/krixis#x",
            "mechanema/kri%2Fxis",
        ] {
            assert!(
                Repository::parse(value).is_err(),
                "{value:?} should be refused"
            );
        }
        assert_eq!(
            Repository::parse("a/b/c"),
            Err(RepositoryError::Name("b/c".to_owned()))
        );
    }

    #[test]
    fn a_repository_round_trips_through_json() {
        let repository = Repository::parse("mechanema/krixis").expect("valid");

        let json = serde_json::to_string(&repository).expect("serializes");
        let back: Repository = serde_json::from_str(&json).expect("deserializes");

        assert_eq!(json, "\"mechanema/krixis\"");
        assert_eq!(back, repository);
        assert!(serde_json::from_str::<Repository>("\"mechanema/../x\"").is_err());
    }

    #[test]
    fn base_branches_stay_plain() {
        for branch in ["main", "release-1.2", "dev_2"] {
            assert_eq!(check_branch(branch), Ok(()), "{branch} should pass");
        }
        for branch in ["", "feature/x", "a..b", "-x", ".x", "a b", "a?b", "a%2Fb"] {
            assert!(
                check_branch(branch).is_err(),
                "{branch:?} should be refused"
            );
        }
    }
}
