// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The settings of the GitHub client: the factory's GitHub App and the owner of its forks.

use alloc::borrow::ToOwned;
use alloc::string::String;

use serde::{Deserialize, Serialize};

use super::repository::{Repository, RepositoryError, check_owner};

/// The longest client ID that the settings accept.
const MAX_CLIENT_ID: usize = 64;

/// Settings that the client refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// The client ID is empty, too long, or holds a character outside ASCII letters, digits, `.`,
    /// `-` and `_`.
    #[error("{0:?} is not the client ID of a GitHub App")]
    ClientId(String),
    /// The fork owner is not a GitHub login.
    #[error("the fork owner is invalid: {0}")]
    ForkOwner(#[source] RepositoryError),
}

/// The settings of the GitHub client. They hold no secret: the private key of the App stays with
/// the signer of the host.
///
/// The fork of a managed repository `owner/name` is `fork_owner/name`: the name GitHub gives a
/// fork by default. The operator creates it (see the deployment checklist,
/// `docs/how-to/set-up-github-app-and-fork.md`), and the client checks before each push that it
/// is a fork of that managed repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawSettings", into = "RawSettings")]
pub struct GitHubSettings {
    app_client_id: String,
    fork_owner: String,
}

impl GitHubSettings {
    /// The settings of the App `app_client_id`, whose forks belong to `fork_owner`.
    ///
    /// # Errors
    ///
    /// Returns a [`SettingsError`] when the client ID or the fork owner is invalid.
    pub fn new(app_client_id: &str, fork_owner: &str) -> Result<Self, SettingsError> {
        let valid = !app_client_id.is_empty()
            && app_client_id.len() <= MAX_CLIENT_ID
            && app_client_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
        if !valid {
            return Err(SettingsError::ClientId(app_client_id.to_owned()));
        }
        check_owner(fork_owner).map_err(SettingsError::ForkOwner)?;
        Ok(Self {
            app_client_id: app_client_id.to_owned(),
            fork_owner: fork_owner.to_owned(),
        })
    }

    /// The client ID of the App: the `iss` claim of its JWT. GitHub recommends it over the App ID.
    #[must_use]
    pub fn app_client_id(&self) -> &str {
        &self.app_client_id
    }

    /// The account that owns the forks of the factory.
    #[must_use]
    pub fn fork_owner(&self) -> &str {
        &self.fork_owner
    }

    /// The fork of `managed`: `fork_owner/<name of managed>`.
    ///
    /// # Errors
    ///
    /// Returns [`RouteError::SameOwner`] when the fork owner owns `managed`: a fork must belong
    /// to the factory's own account, and GitHub gives a fork in the same account another name.
    ///
    /// [`RouteError::SameOwner`]: super::RouteError::SameOwner
    pub fn fork_of(&self, managed: &Repository) -> Result<Repository, super::RouteError> {
        if managed.owner().eq_ignore_ascii_case(&self.fork_owner) {
            return Err(super::RouteError::SameOwner {
                managed: managed.clone(),
            });
        }
        Repository::new(&self.fork_owner, managed.name()).map_err(super::RouteError::Repository)
    }
}

/// The serialized form of [`GitHubSettings`], checked on the way in.
#[derive(Serialize, Deserialize)]
struct RawSettings {
    app_client_id: String,
    fork_owner: String,
}

impl TryFrom<RawSettings> for GitHubSettings {
    type Error = SettingsError;

    fn try_from(raw: RawSettings) -> Result<Self, Self::Error> {
        Self::new(&raw.app_client_id, &raw.fork_owner)
    }
}

impl From<GitHubSettings> for RawSettings {
    fn from(settings: GitHubSettings) -> Self {
        Self {
            app_client_id: settings.app_client_id,
            fork_owner: settings.fork_owner,
        }
    }
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{GitHubSettings, SettingsError};
    use crate::github::{Repository, RouteError};

    #[test]
    fn the_fork_of_a_managed_repository_keeps_its_name() {
        let settings = GitHubSettings::new("Iv23liTEST", "krixis-factory").expect("valid");
        let managed = Repository::parse("mechanema/krixis").expect("valid");

        let fork = settings.fork_of(&managed).expect("a fork");

        assert_eq!(fork.full_name(), "krixis-factory/krixis");
    }

    #[test]
    fn a_fork_owner_that_owns_the_managed_repository_is_refused() {
        let settings = GitHubSettings::new("Iv23liTEST", "Mechanema").expect("valid");
        let managed = Repository::parse("mechanema/krixis").expect("valid");

        assert!(matches!(
            settings.fork_of(&managed),
            Err(RouteError::SameOwner { .. })
        ));
    }

    #[test]
    fn invalid_settings_are_refused() {
        assert!(matches!(
            GitHubSettings::new("", "krixis-factory"),
            Err(SettingsError::ClientId(_))
        ));
        assert!(matches!(
            GitHubSettings::new("Iv23li\"x", "krixis-factory"),
            Err(SettingsError::ClientId(_))
        ));
        assert!(matches!(
            GitHubSettings::new("Iv23liTEST", "krixis/factory"),
            Err(SettingsError::ForkOwner(_))
        ));
        assert!(
            serde_json::from_str::<GitHubSettings>(
                r#"{"app_client_id": "Iv23liTEST", "fork_owner": "-x"}"#
            )
            .is_err()
        );
    }
}
