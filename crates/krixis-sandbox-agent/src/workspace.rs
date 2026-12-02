// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The workspace directory, and the paths that lead into it.
//!
//! Every path of a request is relative to the workspace. Before any read, write or working
//! directory, [`Workspace::resolve`] turns it into its real path:
//!
//! - an empty path, an absolute path, a `..` segment or a NUL byte is refused at once;
//! - each component is looked up without following it. A symbolic link is replaced by its
//!   target, and the lookup goes on. A target that leads outside the workspace is refused. An
//!   absolute target is allowed only when it names a path inside the workspace.
//!
//! The file operations then go through a [`cap_std::fs::Dir`] opened on the workspace. It refuses
//! any path that leaves the directory, symbolic links included: on Linux the kernel enforces it
//! with `openat2` and `RESOLVE_BENEATH`. If a running command swaps a directory for a symbolic
//! link between the check and the operation, the operation fails instead of escaping.
//!
//! The working directory of a command is checked the same way, but the command itself can still
//! change directory: argv checks belong to the policy of the control plane.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};

use cap_std::ambient_authority;
use cap_std::fs::Dir;

use crate::protocol::{Content, ReadResponse, WriteResponse};

/// How many symbolic links one path may go through.
const MAX_SYMLINKS: usize = 40;

/// Why a path or a file operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// The path is empty, absolute, or holds a `..` segment or a NUL byte.
    #[error("invalid path {path:?}: {reason}")]
    InvalidPath {
        /// The path of the request.
        path: String,
        /// Why it is invalid.
        reason: &'static str,
    },
    /// The path leads outside the workspace.
    #[error("path {0:?} leads outside the workspace")]
    OutsideWorkspace(String),
    /// The path does not exist, or does not have the expected type.
    #[error("{path:?}: {reason}")]
    NotFound {
        /// The path of the request.
        path: String,
        /// What is missing.
        reason: &'static str,
    },
    /// A file system error.
    #[error("{path:?}: {source}")]
    Io {
        /// The path of the request.
        path: String,
        /// The error.
        #[source]
        source: io::Error,
    },
}

/// A path of the workspace after [`Workspace::resolve`]: relative, with no `.`, `..` or symbolic
/// link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    relative: PathBuf,
    exists: bool,
}

impl ResolvedPath {
    /// The path, relative to the workspace. Empty for the workspace itself.
    pub fn relative(&self) -> &Path {
        &self.relative
    }

    /// Whether the path existed when it was resolved.
    pub fn exists(&self) -> bool {
        self.exists
    }

    /// The path as the protocol reports it: `.` for the workspace itself.
    pub fn display(&self) -> String {
        if self.relative.as_os_str().is_empty() {
            ".".to_owned()
        } else {
            self.relative.to_string_lossy().into_owned()
        }
    }
}

/// The workspace directory of the sandbox.
#[derive(Debug)]
pub struct Workspace {
    /// The canonical path of the workspace.
    root: PathBuf,
    /// The path the workspace was opened with, when it differs from `root`.
    alias: Option<PathBuf>,
    dir: Dir,
}

impl Workspace {
    /// Opens the workspace directory.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the directory does not exist or cannot be opened.
    pub fn open(path: &Path) -> io::Result<Self> {
        // On macOS, temporary directories live under /var, a link to /private/var: keep both
        // forms to recognize absolute symbolic links into the workspace.
        let root = std::fs::canonicalize(path)?;
        let alias = (path != root && path.is_absolute()).then(|| path.to_path_buf());
        let dir = Dir::open_ambient_dir(&root, ambient_authority())?;
        Ok(Self { root, alias, dir })
    }

    /// The canonical path of the workspace.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a path of a request to its real path inside the workspace.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::InvalidPath`] for an empty or absolute path, a `..` segment or
    /// a NUL byte, and [`WorkspaceError::OutsideWorkspace`] when a symbolic link leads outside.
    pub fn resolve(&self, path: &str) -> Result<ResolvedPath, WorkspaceError> {
        let mut pending = lexical_components(path)?;
        let mut resolved = PathBuf::new();
        let mut missing = false;
        let mut symlinks = 0;

        while let Some(component) = pending.pop() {
            match component {
                Step::Current => {}
                Step::Parent => {
                    // A path below a missing entry cannot go back up: it does not exist.
                    if missing {
                        return Err(not_found(path, "a parent directory does not exist"));
                    }
                    if !resolved.pop() {
                        return Err(WorkspaceError::OutsideWorkspace(path.to_owned()));
                    }
                }
                Step::Normal(name) => {
                    let candidate = resolved.join(&name);
                    if missing {
                        resolved = candidate;
                        continue;
                    }
                    match self.dir.symlink_metadata(&candidate) {
                        Ok(meta) if meta.file_type().is_symlink() => {
                            symlinks += 1;
                            if symlinks > MAX_SYMLINKS {
                                return Err(io_error(
                                    path,
                                    io::Error::other("too many levels of symbolic links"),
                                ));
                            }
                            let target = self
                                .dir
                                .read_link_contents(&candidate)
                                .map_err(|err| io_error(path, err))?;
                            let relative_target = if target.is_absolute() {
                                resolved = PathBuf::new();
                                self.strip_root(&target).ok_or_else(|| {
                                    WorkspaceError::OutsideWorkspace(path.to_owned())
                                })?
                            } else {
                                target
                            };
                            push_front(&mut pending, &relative_target);
                        }
                        Ok(_) => resolved = candidate,
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {
                            missing = true;
                            resolved = candidate;
                        }
                        Err(err) => return Err(io_error(path, err)),
                    }
                }
            }
        }

        Ok(ResolvedPath {
            relative: resolved,
            exists: !missing,
        })
    }

    /// The absolute path of a directory of the workspace, to run a command in.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Workspace::resolve`], and [`WorkspaceError::NotFound`] when the
    /// path is not an existing directory.
    pub fn resolve_dir(&self, path: Option<&str>) -> Result<PathBuf, WorkspaceError> {
        let Some(path) = path else {
            return Ok(self.root.clone());
        };
        let resolved = self.resolve(path)?;
        let is_dir = resolved.exists
            && (resolved.relative.as_os_str().is_empty()
                || self
                    .dir
                    .metadata(&resolved.relative)
                    .map_err(|err| io_error(path, err))?
                    .is_dir());
        if !is_dir {
            return Err(not_found(path, "not an existing directory"));
        }
        Ok(self.root.join(&resolved.relative))
    }

    /// Reads up to `max_bytes` of a file.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Workspace::resolve`], [`WorkspaceError::NotFound`] when the path
    /// is not an existing file, and [`WorkspaceError::Io`] when the read fails.
    pub fn read(&self, path: &str, max_bytes: u64) -> Result<ReadResponse, WorkspaceError> {
        let resolved = self.resolve(path)?;
        if !resolved.exists || resolved.relative.as_os_str().is_empty() {
            return Err(not_found(path, "not an existing file"));
        }
        let file = self
            .dir
            .open(&resolved.relative)
            .map_err(|err| io_error(path, err))?;
        let meta = file.metadata().map_err(|err| io_error(path, err))?;
        if !meta.is_file() {
            return Err(not_found(path, "not a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|err| io_error(path, err))?;
        let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        let truncated = bytes.len() > limit;
        bytes.truncate(limit);
        Ok(ReadResponse {
            path: resolved.display(),
            size: meta.len(),
            truncated,
            content: Content::from_bytes(bytes),
        })
    }

    /// Writes a file, and creates its missing parent directories.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Workspace::resolve`], [`WorkspaceError::NotFound`] when the path
    /// names the workspace or a directory, and [`WorkspaceError::Io`] when the write fails.
    pub fn write(&self, path: &str, bytes: &[u8]) -> Result<WriteResponse, WorkspaceError> {
        let resolved = self.resolve(path)?;
        let Some(parent) = resolved.relative.parent() else {
            return Err(not_found(path, "the workspace itself is not a file"));
        };
        if resolved.exists
            && self
                .dir
                .symlink_metadata(&resolved.relative)
                .map_err(|err| io_error(path, err))?
                .is_dir()
        {
            return Err(not_found(path, "a directory is not a file"));
        }
        if !parent.as_os_str().is_empty() {
            self.dir
                .create_dir_all(parent)
                .map_err(|err| io_error(path, err))?;
        }
        self.dir
            .write(&resolved.relative, bytes)
            .map_err(|err| io_error(path, err))?;
        Ok(WriteResponse {
            path: resolved.display(),
            bytes_written: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        })
    }

    /// The part of an absolute path below the workspace, if it is inside.
    fn strip_root(&self, target: &Path) -> Option<PathBuf> {
        let roots = core::iter::once(&self.root).chain(self.alias.as_ref());
        roots
            .filter_map(|root| target.strip_prefix(root).ok())
            .next()
            .map(Path::to_path_buf)
    }
}

/// One component of a path that waits to be resolved.
#[derive(Debug)]
enum Step {
    Current,
    Parent,
    Normal(OsString),
}

/// Checks a path of a request, and returns its components in reverse order: the next component
/// to resolve is the last one.
fn lexical_components(path: &str) -> Result<Vec<Step>, WorkspaceError> {
    let invalid = |reason| WorkspaceError::InvalidPath {
        path: path.to_owned(),
        reason,
    };
    if path.is_empty() {
        return Err(invalid("the path is empty"));
    }
    if path.contains('\0') {
        return Err(invalid("the path holds a NUL byte"));
    }
    let mut steps = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                return Err(invalid(
                    "the path is absolute: paths are relative to the workspace",
                ));
            }
            Component::ParentDir => return Err(invalid("the path holds a '..' segment")),
            Component::CurDir => steps.push(Step::Current),
            Component::Normal(name) => steps.push(Step::Normal(name.to_os_string())),
        }
    }
    steps.reverse();
    Ok(steps)
}

/// Puts the components of a symbolic link target in front of the pending components.
fn push_front(pending: &mut Vec<Step>, target: &Path) {
    let steps: Vec<Step> = target
        .components()
        .filter_map(|component| match component {
            Component::CurDir => Some(Step::Current),
            Component::ParentDir => Some(Step::Parent),
            Component::Normal(name) => Some(Step::Normal(OsStr::to_os_string(name))),
            // `strip_root` already removed the root of an absolute target.
            Component::Prefix(_) | Component::RootDir => None,
        })
        .collect();
    pending.extend(steps.into_iter().rev());
}

fn not_found(path: &str, reason: &'static str) -> WorkspaceError {
    WorkspaceError::NotFound {
        path: path.to_owned(),
        reason,
    }
}

fn io_error(path: &str, source: io::Error) -> WorkspaceError {
    WorkspaceError::Io {
        path: path.to_owned(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use similar_asserts::assert_eq;
    use tempfile::TempDir;

    use super::{Workspace, WorkspaceError};
    use crate::protocol::Content;

    /// A temporary workspace, inside a temporary directory that also holds an outside file.
    struct Fixture {
        base: TempDir,
        workspace: Workspace,
    }

    impl Fixture {
        fn new() -> Self {
            let base = tempfile::tempdir().expect("should create a temporary directory");
            fs::create_dir(base.path().join("ws")).expect("should create the workspace");
            fs::write(base.path().join("secret.txt"), "outside").expect("should write outside");
            let workspace =
                Workspace::open(&base.path().join("ws")).expect("should open the workspace");
            Self { base, workspace }
        }

        fn ws(&self) -> &Path {
            self.workspace.root()
        }

        fn outside(&self) -> std::path::PathBuf {
            self.base.path().join("secret.txt")
        }
    }

    #[test]
    fn read_returns_a_file_of_the_workspace() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.ws().join("src")).expect("should create src");
        fs::write(fixture.ws().join("src/main.rs"), "fn main() {}").expect("should write");

        let response = fixture
            .workspace
            .read("src/main.rs", 1024)
            .expect("should read the file");

        assert_eq!(response.path, "src/main.rs");
        assert_eq!(response.size, 12);
        assert!(!response.truncated, "should not truncate a small file");
        assert_eq!(response.content, Content::text("fn main() {}"));
    }

    #[test]
    fn read_truncates_at_max_bytes() {
        let fixture = Fixture::new();
        fs::write(fixture.ws().join("big.txt"), "0123456789").expect("should write");

        let response = fixture.workspace.read("big.txt", 4).expect("should read");

        assert_eq!(response.content, Content::text("0123"));
        assert!(response.truncated, "should flag the truncation");
        assert_eq!(response.size, 10);
    }

    #[test]
    fn refuses_absolute_parent_empty_and_nul_paths() {
        let fixture = Fixture::new();
        let outside = fixture.outside();
        let outside = outside.to_str().expect("should be UTF-8");

        for path in [
            outside,
            "/etc/passwd",
            "../secret.txt",
            "a/../b",
            "",
            "a\0b",
        ] {
            let result = fixture.workspace.read(path, 1024);
            assert!(
                matches!(result, Err(WorkspaceError::InvalidPath { .. })),
                "should refuse {path:?}, got {result:?}"
            );
            let result = fixture.workspace.write(path, b"x");
            assert!(
                matches!(result, Err(WorkspaceError::InvalidPath { .. })),
                "should refuse to write {path:?}, got {result:?}"
            );
        }
    }

    #[test]
    fn refuses_a_symlink_to_a_file_outside() {
        let fixture = Fixture::new();
        symlink(fixture.outside(), fixture.ws().join("link")).expect("should create a link");

        let read = fixture.workspace.read("link", 1024);
        let write = fixture.workspace.write("link", b"overwritten");

        assert!(
            matches!(read, Err(WorkspaceError::OutsideWorkspace(_))),
            "should refuse to read, got {read:?}"
        );
        assert!(
            matches!(write, Err(WorkspaceError::OutsideWorkspace(_))),
            "should refuse to write, got {write:?}"
        );
        assert_eq!(
            fs::read_to_string(fixture.outside()).expect("should read the outside file"),
            "outside"
        );
    }

    #[test]
    fn refuses_a_relative_symlink_that_climbs_out() {
        let fixture = Fixture::new();
        symlink("../secret.txt", fixture.ws().join("up")).expect("should create a link");

        let result = fixture.workspace.read("up", 1024);

        assert!(
            matches!(result, Err(WorkspaceError::OutsideWorkspace(_))),
            "should refuse, got {result:?}"
        );
    }

    #[test]
    fn refuses_a_write_through_a_dangling_symlink_outside() {
        let fixture = Fixture::new();
        let target = fixture.base.path().join("created-outside.txt");
        symlink(&target, fixture.ws().join("dangling")).expect("should create a link");

        let result = fixture.workspace.write("dangling", b"escaped");

        assert!(
            matches!(result, Err(WorkspaceError::OutsideWorkspace(_))),
            "should refuse, got {result:?}"
        );
        assert!(
            !target.exists(),
            "should not create a file outside the workspace"
        );
    }

    #[test]
    fn refuses_a_symlinked_parent_directory_outside() {
        let fixture = Fixture::new();
        symlink(fixture.base.path(), fixture.ws().join("escape")).expect("should create a link");

        let read = fixture.workspace.read("escape/secret.txt", 1024);
        let write = fixture.workspace.write("escape/new.txt", b"escaped");

        assert!(
            matches!(read, Err(WorkspaceError::OutsideWorkspace(_))),
            "should refuse to read, got {read:?}"
        );
        assert!(
            matches!(write, Err(WorkspaceError::OutsideWorkspace(_))),
            "should refuse to write, got {write:?}"
        );
        assert!(
            !fixture.base.path().join("new.txt").exists(),
            "should not create a file outside the workspace"
        );
    }

    #[test]
    fn follows_symlinks_that_stay_inside() {
        let fixture = Fixture::new();
        fs::create_dir_all(fixture.ws().join("real/dir")).expect("should create dirs");
        fs::write(fixture.ws().join("real/dir/file.txt"), "inside").expect("should write");
        symlink("real/dir", fixture.ws().join("rel")).expect("should create a relative link");
        symlink("../real/dir/file.txt", fixture.ws().join("real/up")).expect("should link");
        symlink(fixture.ws().join("real"), fixture.ws().join("abs")).expect("should link");

        let via_relative = fixture
            .workspace
            .read("rel/file.txt", 64)
            .expect("should read");
        let via_parent = fixture.workspace.read("real/up", 64).expect("should read");
        let via_absolute = fixture
            .workspace
            .read("abs/dir/file.txt", 64)
            .expect("should read");

        assert_eq!(via_relative.path, "real/dir/file.txt");
        assert_eq!(via_parent.path, "real/dir/file.txt");
        assert_eq!(via_absolute.path, "real/dir/file.txt");
        assert_eq!(via_absolute.content, Content::text("inside"));
    }

    #[test]
    fn write_through_an_inside_symlink_reports_the_real_path() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.ws().join("docs")).expect("should create docs");
        symlink("docs", fixture.ws().join("alias")).expect("should create a link");

        let response = fixture
            .workspace
            .write("alias/new/notes.md", b"# Notes\n")
            .expect("should write");

        assert_eq!(response.path, "docs/new/notes.md");
        assert_eq!(
            fs::read_to_string(fixture.ws().join("docs/new/notes.md")).expect("should read"),
            "# Notes\n"
        );
    }

    #[test]
    fn refuses_a_symlink_loop() {
        let fixture = Fixture::new();
        symlink("b", fixture.ws().join("a")).expect("should create a link");
        symlink("a", fixture.ws().join("b")).expect("should create a link");

        let result = fixture.workspace.read("a", 64);

        assert!(
            matches!(result, Err(WorkspaceError::Io { .. })),
            "should stop on a loop, got {result:?}"
        );
    }

    #[test]
    fn read_refuses_missing_files_and_directories() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.ws().join("dir")).expect("should create dir");

        for path in ["missing.txt", "dir", "."] {
            let result = fixture.workspace.read(path, 64);
            assert!(
                matches!(result, Err(WorkspaceError::NotFound { .. })),
                "should refuse {path:?}, got {result:?}"
            );
        }
    }

    #[test]
    fn write_refuses_a_directory() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.ws().join("dir")).expect("should create dir");

        let result = fixture.workspace.write("dir", b"x");

        assert!(
            matches!(result, Err(WorkspaceError::NotFound { .. })),
            "should refuse, got {result:?}"
        );
    }

    #[test]
    fn resolve_dir_accepts_directories_inside_only() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.ws().join("crate")).expect("should create dir");
        fs::write(fixture.ws().join("file"), "").expect("should write");
        symlink(fixture.base.path(), fixture.ws().join("out")).expect("should create a link");

        let root = fixture.workspace.resolve_dir(None).expect("should resolve");
        let dir = fixture
            .workspace
            .resolve_dir(Some("crate"))
            .expect("should resolve");

        assert_eq!(root, fixture.ws());
        assert_eq!(dir, fixture.ws().join("crate"));
        assert!(
            matches!(
                fixture.workspace.resolve_dir(Some("file")),
                Err(WorkspaceError::NotFound { .. })
            ),
            "should refuse a file"
        );
        assert!(
            matches!(
                fixture.workspace.resolve_dir(Some("out")),
                Err(WorkspaceError::OutsideWorkspace(_))
            ),
            "should refuse a link outside"
        );
    }
}
