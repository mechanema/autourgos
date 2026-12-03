// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The run index in files, instead of D1.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use krixis_core::id::RunId;
use krixis_core::run::Phase;
use krixis_core::units::Timestamp;
use serde::{Deserialize, Serialize};

use crate::local::error::LocalError;

/// The row of one run in the index: its state, updated on each state change (`UpdateRunIndex`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexRow {
    /// The run.
    pub run_id: RunId,
    /// The name of its state in the specification, such as `HardGates`.
    pub state: String,
    /// The state, with the reason of an escalation or a close.
    pub phase: Phase,
    /// When the runner recorded the change: at the end of the call of the loop that made it.
    pub updated_at: Timestamp,
}

/// The run index: one row per run, `<dir>/<run_id>.json`, replaced on each state change. It is a
/// derived view, as D1 is: the run storage wins when they disagree.
#[derive(Debug, Clone)]
pub struct RunIndex {
    dir: PathBuf,
}

impl RunIndex {
    /// The index in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The file of the row of `run`.
    #[must_use]
    pub fn path(&self, run: &RunId) -> PathBuf {
        self.dir.join(format!("{run}.json"))
    }

    /// Replaces the row of `run` with `phase`, entered at `at`.
    ///
    /// # Errors
    ///
    /// Returns [`LocalError::Write`] when the row cannot be written.
    pub fn record(&self, run: &RunId, phase: Phase, at: Timestamp) -> Result<(), LocalError> {
        let row = IndexRow {
            run_id: run.clone(),
            state: phase.name().to_owned(),
            phase,
            updated_at: at,
        };
        let path = self.path(run);
        let failed = |source: io::Error| LocalError::Write {
            path: path.clone(),
            source,
        };
        let mut json = serde_json::to_vec_pretty(&row).map_err(|error| failed(error.into()))?;
        json.push(b'\n');
        fs::create_dir_all(&self.dir).map_err(failed)?;
        let mut temp = tempfile::Builder::new()
            .prefix(".krixis-")
            .tempfile_in(&self.dir)
            .map_err(failed)?;
        temp.write_all(&json).map_err(failed)?;
        temp.persist(&path).map_err(|error| failed(error.error))?;
        Ok(())
    }

    /// The row of `run`, if it has one.
    ///
    /// # Errors
    ///
    /// Returns a [`LocalError`] when the row cannot be read or does not parse.
    pub fn read(&self, run: &RunId) -> Result<Option<IndexRow>, LocalError> {
        let path = self.path(run);
        match fs::read(&path) {
            Ok(json) => serde_json::from_slice(&json)
                .map(Some)
                .map_err(|source| LocalError::Parse { path, source }),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(LocalError::Read { path, source }),
        }
    }

    /// The directory of the index.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use krixis_core::id::RunId;
    use krixis_core::run::{ActivePhase, EscalationReason, Phase};
    use krixis_core::units::Timestamp;
    use similar_asserts::assert_eq;

    use super::RunIndex;

    #[test]
    fn each_state_change_replaces_the_row_of_the_run() {
        let directory = tempfile::tempdir().expect("should create a directory");
        let index = RunIndex::new(directory.path().join("index"));
        let run = RunId::new("krixis-a").expect("the run id should be valid");

        index
            .record(&run, Phase::Active(ActivePhase::Triage), Timestamp(1))
            .expect("should record");
        index
            .record(
                &run,
                Phase::Escalated(EscalationReason::SterileLoop),
                Timestamp(2),
            )
            .expect("should record");
        let row = index
            .read(&run)
            .expect("should read")
            .expect("the run should have a row");

        assert_eq!(row.state, "Escalated");
        assert_eq!(row.phase, Phase::Escalated(EscalationReason::SterileLoop));
        assert_eq!(row.updated_at, Timestamp(2));
    }

    #[test]
    fn a_run_with_no_row_reads_as_none() {
        let directory = tempfile::tempdir().expect("should create a directory");
        let index = RunIndex::new(directory.path());
        let run = RunId::new("krixis-a").expect("the run id should be valid");

        assert_eq!(index.read(&run).expect("should read"), None);
    }
}
