// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The workspace of a local run, seeded from a local directory.
//!
//! In the Worker, the control plane hands the repository tarball at the target commit to the
//! sandbox (issue #7). Locally, the runner copies a directory given on the command line into a new
//! workspace. The repository itself is never changed: the agents work on the copy.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The name of the Git directory, which a repository tarball never holds.
const GIT_DIR: &str = ".git";

/// Why a repository could not be copied into the workspace.
#[derive(Debug, thiserror::Error)]
pub enum SeedError {
    /// The repository is not a directory.
    #[error("{0:?} is not a directory")]
    NotADirectory(PathBuf),
    /// The repository holds a symbolic link. The runner does not follow it, nor copy it: its
    /// target could lead outside the workspace.
    #[error("{0:?} is a symbolic link: the workspace copies no symbolic link")]
    SymbolicLink(PathBuf),
    /// The repository holds a file that is neither a regular file nor a directory, such as a socket
    /// or a pipe.
    #[error("{0:?} is not a regular file nor a directory")]
    SpecialFile(PathBuf),
    /// A file or a directory could not be read or written.
    #[error("cannot copy {path:?}: {source}")]
    Io {
        /// The file or the directory.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },
}

/// Copies the repository `from` into the directory `to`: every directory, and every regular file
/// with its permissions. Each entry named `.git`, at any depth, is left out, as a tarball leaves
/// it out. A symbolic link or a special file fails the copy: it never copies half a repository
/// silently.
///
/// Returns the number of files copied.
///
/// # Errors
///
/// Returns a [`SeedError`] when `from` is not a directory, holds a symbolic link or a special
/// file, or a file cannot be copied.
pub fn copy_repository(from: &Path, to: &Path) -> Result<u64, SeedError> {
    let metadata = fs::metadata(from).map_err(|source| SeedError::Io {
        path: from.to_path_buf(),
        source,
    })?;
    if !metadata.is_dir() {
        return Err(SeedError::NotADirectory(from.to_path_buf()));
    }
    copy_directory(from, to)
}

/// The error of an I/O operation on `path`.
fn io_error(path: &Path) -> impl FnOnce(io::Error) -> SeedError {
    let path = path.to_path_buf();
    move |source| SeedError::Io { path, source }
}

fn copy_directory(from: &Path, to: &Path) -> Result<u64, SeedError> {
    fs::create_dir_all(to).map_err(io_error(to))?;
    let mut entries = fs::read_dir(from)
        .map_err(io_error(from))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_error(from))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    let mut copied: u64 = 0;
    for entry in entries {
        if entry.file_name() == GIT_DIR {
            continue;
        }
        let source = entry.path();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().map_err(io_error(&source))?;
        if kind.is_symlink() {
            return Err(SeedError::SymbolicLink(source));
        } else if kind.is_dir() {
            copied = copied.saturating_add(copy_directory(&source, &target)?);
        } else if kind.is_file() {
            fs::copy(&source, &target).map_err(io_error(&source))?;
            copied = copied.saturating_add(1);
        } else {
            return Err(SeedError::SpecialFile(source));
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use similar_asserts::assert_eq;

    use super::{SeedError, copy_repository};

    #[test]
    fn it_copies_files_and_their_mode_without_git() {
        let repo = tempfile::tempdir().expect("should create the repository");
        let workspace = tempfile::tempdir().expect("should create the workspace");
        fs::create_dir_all(repo.path().join("src")).expect("should create src");
        fs::create_dir_all(repo.path().join(".git/objects")).expect("should create .git");
        fs::create_dir_all(repo.path().join("vendor/lib/.git"))
            .expect("should create a nested .git");
        fs::write(repo.path().join("src/lib.rs"), "pub fn f() {}\n").expect("should write");
        fs::write(repo.path().join(".git/HEAD"), "ref: refs/heads/main\n").expect("should write");
        fs::write(repo.path().join("run.sh"), "#!/bin/sh\n").expect("should write");
        fs::set_permissions(
            repo.path().join("run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .expect("should set the mode");

        let copied = copy_repository(repo.path(), workspace.path()).expect("should copy");

        assert_eq!(copied, 2);
        assert_eq!(
            fs::read_to_string(workspace.path().join("src/lib.rs")).expect("should read"),
            "pub fn f() {}\n"
        );
        let mode = fs::metadata(workspace.path().join("run.sh"))
            .expect("should stat")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755, "the mode should be kept");
        assert!(
            !workspace.path().join(".git").exists(),
            "the Git directory should be left out"
        );
        assert!(
            !workspace.path().join("vendor/lib/.git").exists(),
            "a nested Git directory should be left out"
        );
    }

    #[test]
    fn a_symbolic_link_fails_the_copy() {
        let repo = tempfile::tempdir().expect("should create the repository");
        let workspace = tempfile::tempdir().expect("should create the workspace");
        symlink("/etc/passwd", repo.path().join("passwd")).expect("should create a link");

        let result = copy_repository(repo.path(), workspace.path());

        assert!(
            matches!(result, Err(SeedError::SymbolicLink(_))),
            "should refuse the link: {result:?}"
        );
    }

    #[test]
    fn a_file_is_not_a_repository() {
        let repo = tempfile::tempdir().expect("should create the repository");
        let file = repo.path().join("intent.json");
        fs::write(&file, "{}").expect("should write");

        let result = copy_repository(&file, repo.path());

        assert!(
            matches!(result, Err(SeedError::NotADirectory(_))),
            "should refuse a file: {result:?}"
        );
    }
}
