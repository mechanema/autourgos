// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The run artifacts in a directory, instead of R2.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use krixis_orchestrator::{ArtifactError, ArtifactStore, Stored};

/// The prefix of the temporary file of each write, next to its key.
const TEMP_PREFIX: &str = ".krixis-";

/// The run artifacts in a directory: the key `runs/<run_id>/intent.json` is the file
/// `<root>/runs/<run_id>/intent.json`, so the directory follows the R2 layout of section 8.
///
/// Each key is written once, as in R2: a write goes to a temporary file, then is linked to its
/// key, which fails when the key exists. A key is never overwritten, and never seen half written.
///
/// A key is a relative path of segments of `[A-Za-z0-9._-]`, never `.` or `..`: the store refuses
/// any other, so no key leaves the directory.
///
/// The file operations block: the files are small, and the runner awaits on one thread.
#[derive(Debug, Clone)]
pub struct DirArtifacts {
    root: PathBuf,
}

impl DirArtifacts {
    /// The artifacts under `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The directory of the artifacts.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The file of `key`.
    ///
    /// # Errors
    ///
    /// Returns an [`ArtifactError`] when `key` is not a relative path of plain segments.
    pub fn path(&self, key: &str) -> Result<PathBuf, ArtifactError> {
        let valid = !key.is_empty()
            && key.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            });
        if !valid {
            return Err(ArtifactError(format!("invalid artifact key {key:?}")));
        }
        Ok(self.root.join(key))
    }
}

impl ArtifactStore for DirArtifacts {
    async fn put(&self, key: &str, body: Vec<u8>) -> Result<Stored, ArtifactError> {
        let path = self.path(key)?;
        let failed = |error: io::Error| ArtifactError(format!("cannot write {key}: {error}"));
        let parent = path
            .parent()
            .ok_or_else(|| ArtifactError(format!("the key {key:?} has no directory")))?;
        fs::create_dir_all(parent).map_err(failed)?;
        let mut temp = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(parent)
            .map_err(failed)?;
        temp.write_all(&body).map_err(failed)?;
        temp.as_file().sync_all().map_err(failed)?;
        // The link fails when the key exists: no check-then-write race, and no overwrite. The
        // temporary file is removed when `temp` drops.
        match fs::hard_link(temp.path(), &path) {
            Ok(()) => Ok(Stored::Created),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(Stored::Existing),
            Err(error) => Err(failed(error)),
        }
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, ArtifactError> {
        let path = self.path(key)?;
        match fs::read(&path) {
            Ok(body) => Ok(Some(body)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(ArtifactError(format!("cannot read {key}: {error}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use krixis_orchestrator::{ArtifactStore as _, Stored};
    use similar_asserts::assert_eq;

    use super::DirArtifacts;

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("should build a runtime")
            .block_on(future)
    }

    #[test]
    fn a_key_is_a_file_under_the_root() {
        let root = tempfile::tempdir().expect("should create a directory");
        let store = DirArtifacts::new(root.path());

        let stored =
            block_on(store.put("runs/krixis-a/intent.json", b"{}".to_vec())).expect("should write");

        assert_eq!(stored, Stored::Created);
        assert_eq!(
            fs::read(root.path().join("runs/krixis-a/intent.json")).expect("should read"),
            b"{}".to_vec()
        );
        assert_eq!(
            block_on(store.get("runs/krixis-a/intent.json")).expect("should read"),
            Some(b"{}".to_vec())
        );
    }

    #[test]
    fn a_key_is_written_once() {
        let root = tempfile::tempdir().expect("should create a directory");
        let store = DirArtifacts::new(root.path());
        block_on(store.put("runs/krixis-a/plans/1.json", b"first".to_vec())).expect("should write");

        let again = block_on(store.put("runs/krixis-a/plans/1.json", b"second".to_vec()))
            .expect("should answer");

        assert_eq!(again, Stored::Existing);
        assert_eq!(
            block_on(store.get("runs/krixis-a/plans/1.json")).expect("should read"),
            Some(b"first".to_vec())
        );
        let names: Vec<String> = fs::read_dir(root.path().join("runs/krixis-a/plans"))
            .expect("should list")
            .map(|entry| {
                entry
                    .expect("should read an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec!["1.json".to_owned()],
            "no temporary file should be left"
        );
    }

    #[test]
    fn a_missing_key_reads_as_none() {
        let root = tempfile::tempdir().expect("should create a directory");
        let store = DirArtifacts::new(root.path());

        let body = block_on(store.get("runs/krixis-a/patches/1.patch")).expect("should answer");

        assert_eq!(body, None);
    }

    #[test]
    fn keys_that_leave_the_directory_are_refused() {
        let root = tempfile::tempdir().expect("should create a directory");
        let store = DirArtifacts::new(root.path().join("out"));

        for key in [
            "",
            "/etc/passwd",
            "../escape",
            "runs/../../escape",
            "runs/./intent.json",
            "runs//intent.json",
            "runs/krixis-a/",
            "runs\\krixis-a",
            "runs/krixis a/intent.json",
        ] {
            assert!(
                block_on(store.put(key, b"x".to_vec())).is_err(),
                "should refuse to write {key:?}"
            );
            assert!(
                block_on(store.get(key)).is_err(),
                "should refuse to read {key:?}"
            );
        }
        assert!(
            !root.path().join("escape").exists(),
            "nothing should be written outside the root"
        );
    }
}
