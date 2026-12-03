// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The inputs of a local run: the intent, the local configuration and the recorded responses.

use std::fs;
use std::path::Path;

use krixis_agent::MessagesResponse;
use krixis_core::id::Login;
use krixis_core::run::RunConfig;
use krixis_orchestrator::{Intent, Settings};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::local::error::LocalError;

/// The local configuration: what the queue consumer and the Worker give the run's Durable Object,
/// in one file.
///
/// Each part is a type of `krixis-core` or `krixis-orchestrator`, unchanged: the intent stays the
/// production contract, and gets no field for local mode.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalConfig {
    /// The requester of the run, as `Start::requester`.
    pub requester: Login,
    /// The limits and the settings of the run, as `Start::config`. `github_writes` must be
    /// `false`.
    pub run: RunConfig,
    /// The settings of the loop: the JSON of `KRIXIS_RUN_SETTINGS` in the Worker. The rubrics are
    /// required: a decision gate with no rubric fails its call.
    pub settings: Settings,
}

impl LocalConfig {
    /// Checks what local mode requires.
    ///
    /// # Errors
    ///
    /// Returns [`LocalError::GitHubWrites`] when the run would write to GitHub.
    pub const fn check(&self) -> Result<(), LocalError> {
        if self.run.github_writes {
            return Err(LocalError::GitHubWrites);
        }
        Ok(())
    }
}

/// The inputs of a local run, read and checked.
#[derive(Debug, Clone)]
pub struct Inputs {
    /// The intent of the run.
    pub intent: Intent,
    /// The local configuration.
    pub config: LocalConfig,
    /// The recorded Anthropic Messages responses, in the order of the model calls of the run.
    pub responses: Vec<MessagesResponse>,
}

impl Inputs {
    /// Reads the intent, the local configuration and the recorded responses from their files.
    ///
    /// # Errors
    ///
    /// Returns a [`LocalError`] when a file cannot be read or does not parse, or when the
    /// configuration fails [`LocalConfig::check`].
    pub fn read(intent: &Path, config: &Path, responses: &Path) -> Result<Self, LocalError> {
        let inputs = Self {
            intent: read_json(intent)?,
            config: read_json(config)?,
            responses: read_json(responses)?,
        };
        inputs.config.check()?;
        Ok(inputs)
    }
}

/// Reads and parses one JSON file.
fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, LocalError> {
    let text = fs::read(path).map_err(|source| LocalError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_slice(&text).map_err(|source| LocalError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::Inputs;
    use crate::local::error::LocalError;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/local")
            .join(name)
    }

    #[test]
    fn the_fixtures_read() {
        let inputs = Inputs::read(
            &fixture("intent.json"),
            &fixture("config.json"),
            &fixture("responses.json"),
        )
        .expect("should read the fixtures");

        assert_eq!(inputs.intent.run_id.as_str(), "krixis-local-greet");
        assert!(
            !inputs.config.run.github_writes,
            "the fixture should keep GitHub writes off"
        );
        assert!(
            inputs.config.settings.rubrics.triage.is_some(),
            "the fixture should hold the rubrics"
        );
        assert!(
            !inputs.responses.is_empty(),
            "the fixture should hold responses"
        );
    }

    #[test]
    fn a_configuration_with_github_writes_is_refused() {
        let directory = tempfile::tempdir().expect("should create a directory");
        let text = fs::read_to_string(fixture("config.json")).expect("should read the fixture");
        let config = directory.path().join("config.json");
        fs::write(
            &config,
            text.replace("\"github_writes\": false", "\"github_writes\": true"),
        )
        .expect("should write");

        let result = Inputs::read(&fixture("intent.json"), &config, &fixture("responses.json"));

        assert!(
            matches!(result, Err(LocalError::GitHubWrites)),
            "should refuse GitHub writes: {result:?}"
        );
    }

    #[test]
    fn an_unknown_field_of_the_configuration_is_refused() {
        let directory = tempfile::tempdir().expect("should create a directory");
        let text = fs::read_to_string(fixture("config.json")).expect("should read the fixture");
        let config = directory.path().join("config.json");
        fs::write(&config, text.replacen('{', "{\"repo\": \"/tmp\",", 1)).expect("should write");

        let result = Inputs::read(&fixture("intent.json"), &config, &fixture("responses.json"));

        assert!(
            matches!(result, Err(LocalError::Parse { .. })),
            "should refuse an unknown field: {result:?}"
        );
    }

    #[test]
    fn a_missing_file_names_its_path() {
        let missing = fixture("missing.json");

        let result = Inputs::read(
            &missing,
            &fixture("config.json"),
            &fixture("responses.json"),
        );

        match result {
            Err(LocalError::Read { path, .. }) => assert_eq!(path, missing),
            other => panic!("should fail to read the intent: {other:?}"),
        }
    }
}
