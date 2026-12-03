// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Repositories in which git writes real patches, the way `krixis-sandbox-agent` does, and patches
//! written by hand.
//!
//! Git runs as in `crates/krixis-sandbox-agent/src/diff.rs`: a cleared environment with `PATH` only,
//! no system or global configuration, the Git directory and the index outside the work tree, and
//! the same diff flags. No developer setting, such as `diff.noprefix`, `diff.mnemonicPrefix` or
//! `core.quotePath`, changes the patches.
//!
//! Each real patch is checked against `git diff --raw -z` of the same trees: the paths, the modes
//! and the blob ids that the parser reads must be the ones that git lists. With `-z`, git writes
//! the paths verbatim, so the check does not depend on the quoting that the parser decodes.

use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use krixis_policy::{
    BlobIds, ChangeKind, FileChange, FileMode, FileSide, ForbiddenPaths, RepoPath, parse_patch,
};
use similar_asserts::assert_eq;
use tempfile::TempDir;

/// The diff flags of the sandbox agent, before the baseline tree.
const DIFF_FLAGS: [&str; 8] = [
    "diff",
    "--cached",
    "--binary",
    "--full-index",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
];

/// The object name of a missing side, with SHA-1.
pub(crate) const ZERO: &str = "0000000000000000000000000000000000000000";

/// An object name of a blob, for the patches written by hand.
pub(crate) const OLD_ID: &str = "1111111111111111111111111111111111111111";

/// Another object name of a blob, for the patches written by hand.
pub(crate) const NEW_ID: &str = "2222222222222222222222222222222222222222";

/// A work tree with its Git directory and its index outside it, as the sandbox agent keeps them.
pub(crate) struct Repo {
    _state: TempDir,
    work: TempDir,
    git_dir: PathBuf,
    index: PathBuf,
    baseline: Option<String>,
}

impl Repo {
    /// An empty work tree, with an initialized Git directory.
    pub(crate) fn new() -> Self {
        let state = tempfile::tempdir().expect("should create the state directory");
        let work = tempfile::tempdir().expect("should create the work tree");
        let git_dir = state.path().join("baseline.git");
        let repo = Self {
            index: git_dir.join("krixis-index"),
            git_dir,
            _state: state,
            work,
            baseline: None,
        };
        repo.run(&["init", "--quiet"]);
        repo
    }

    /// The absolute path of `relative` in the work tree.
    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.work.path().join(relative)
    }

    /// Writes `contents` to `relative`, with its parent directories.
    pub(crate) fn write(&self, relative: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("should create the parent directories");
        }
        fs::write(&path, contents).expect("should write the file");
    }

    /// Removes the file or the symbolic link `relative`.
    pub(crate) fn remove(&self, relative: &str) {
        fs::remove_file(self.path(relative)).expect("should remove the file");
    }

    /// Sets the permission bits of `relative`.
    pub(crate) fn chmod(&self, relative: &str, mode: u32) {
        fs::set_permissions(self.path(relative), fs::Permissions::from_mode(mode))
            .expect("should set the permissions");
    }

    /// Creates the symbolic link `relative`, to `target`.
    pub(crate) fn symlink(&self, target: &str, relative: &str) {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("should create the parent directories");
        }
        symlink(target, path).expect("should create the symbolic link");
    }

    /// Creates a repository at `relative`, with one commit, or adds a commit to it: `git add`
    /// turns it into a gitlink.
    pub(crate) fn commit_nested(&self, relative: &str) {
        let nested = self.path(relative);
        if !nested.join(".git").exists() {
            fs::create_dir_all(&nested).expect("should create the nested repository");
            nested_git(&nested, &["init", "--quiet"]);
        }
        nested_git(
            &nested,
            &["commit", "--quiet", "--allow-empty", "-m", "nested"],
        );
    }

    /// Records the work tree as it is now as the baseline, as `Differ::record_baseline` does.
    pub(crate) fn baseline(&mut self) {
        if self.index.exists() {
            fs::remove_file(&self.index).expect("should reset the index");
        }
        self.run(&["add", "--all"]);
        let tree = self.run(&["write-tree"]);
        self.baseline = Some(
            String::from_utf8(tree)
                .expect("the tree id should be UTF-8")
                .trim()
                .to_owned(),
        );
    }

    /// The patch from the baseline to the work tree, as `Differ::diff` writes it.
    ///
    /// The files that the parser reads must be the ones that `git diff --raw -z` lists.
    pub(crate) fn diff(&self) -> Vec<u8> {
        let patch = self.diff_with(&DIFF_FLAGS);
        let files = parse_patch(&patch).unwrap_or_else(|error| {
            panic!(
                "the parser should read the patch of git, but {error}:\n{}",
                String::from_utf8_lossy(&patch)
            )
        });
        let mut raw = vec!["diff", "--raw", "-z", "--no-abbrev"];
        raw.extend(
            DIFF_FLAGS
                .iter()
                .skip(1)
                .filter(|flag| **flag != "--binary"),
        );
        assert_eq!(
            without_content(files),
            raw_changes(&self.diff_with(&raw)),
            "the parser should read the files that `git diff --raw -z` lists"
        );
        patch
    }

    /// The output of `git <flags> <baseline> --`, after `git add --all`.
    pub(crate) fn diff_with(&self, flags: &[&str]) -> Vec<u8> {
        let tree = self
            .baseline
            .as_deref()
            .expect("should record a baseline first");
        self.run(&["add", "--all"]);
        let mut args = flags.to_vec();
        args.extend([tree, "--"]);
        self.run(&args)
    }

    /// A Git command on the work tree, with the Git directory and the index of the agent.
    fn git(&self) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", self.work.path())
            .env("GIT_INDEX_FILE", &self.index)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.autocrlf=false",
            ])
            .current_dir(self.work.path())
            .stdin(Stdio::null());
        command
    }

    /// Runs a Git command to its end, and returns its standard output.
    fn run(&self, args: &[&str]) -> Vec<u8> {
        let output = self.git().args(args).output().expect("should run git");
        assert!(
            output.status.success(),
            "git {args:?} should succeed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
}

/// Runs Git in the nested repository `dir`, with an identity for its commits and no configuration
/// of the machine.
fn nested_git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LC_ALL", "C")
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .status()
        .expect("should run git");
    assert!(status.success(), "git {args:?} should succeed");
}

/// What `git diff --raw -z` can tell of a change: everything but the content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawChange {
    kind: ChangeKind,
    old: Option<FileSide>,
    new: Option<FileSide>,
    index: Option<BlobIds>,
}

/// The files of the parser, without their content.
fn without_content(files: Vec<FileChange>) -> Vec<RawChange> {
    files
        .into_iter()
        .map(|file| RawChange {
            kind: file.kind,
            old: file.old,
            new: file.new,
            index: file.index,
        })
        .collect()
}

/// The changes of `git diff --raw -z --no-renames --full-index`: `:<old mode> <new mode> <old id>
/// <new id> <status>`, a NUL, the path and a NUL. A change of type, `T`, is a deletion and a
/// creation in the patch.
fn raw_changes(raw: &[u8]) -> Vec<RawChange> {
    let mut fields = raw.split(|byte| *byte == 0);
    let mut changes = Vec::new();
    while let Some(entry) = fields.next() {
        if entry.is_empty() {
            continue;
        }
        let entry = std::str::from_utf8(entry).expect("the raw entry should be ASCII");
        let path = fields.next().expect("should list the path after the entry");
        let path = RepoPath::new(std::str::from_utf8(path).expect("the path should be UTF-8"))
            .expect("the path should normalize");
        let parts: Vec<&str> = entry
            .strip_prefix(':')
            .expect("the raw entry should start with `:`")
            .split(' ')
            .collect();
        let [old_mode, new_mode, old_id, new_id, status] = parts[..] else {
            panic!("unexpected raw entry {entry:?}");
        };
        let side = |mode: &str| {
            raw_mode(mode).map(|mode| FileSide {
                path: path.clone(),
                mode,
            })
        };
        let ids = |old: &str, new: &str| BlobIds {
            old: old.to_owned(),
            new: new.to_owned(),
        };
        match status {
            "A" => changes.push(RawChange {
                kind: ChangeKind::Added,
                old: None,
                new: side(new_mode),
                index: Some(ids(old_id, new_id)),
            }),
            "D" => changes.push(RawChange {
                kind: ChangeKind::Deleted,
                old: side(old_mode),
                new: None,
                index: Some(ids(old_id, new_id)),
            }),
            "M" => changes.push(RawChange {
                kind: ChangeKind::Modified,
                old: side(old_mode),
                new: side(new_mode),
                index: (old_id != new_id).then(|| ids(old_id, new_id)),
            }),
            "T" => {
                let zero = "0".repeat(old_id.len());
                changes.push(RawChange {
                    kind: ChangeKind::Deleted,
                    old: side(old_mode),
                    new: None,
                    index: Some(ids(old_id, &zero)),
                });
                changes.push(RawChange {
                    kind: ChangeKind::Added,
                    old: None,
                    new: side(new_mode),
                    index: Some(ids(&zero, new_id)),
                });
            }
            other => panic!("unexpected raw status {other:?}"),
        }
    }
    changes
}

/// The mode of a raw entry, or `None` for `000000`, a side that does not exist.
fn raw_mode(mode: &str) -> Option<FileMode> {
    match mode {
        "000000" => None,
        "100644" => Some(FileMode::Regular),
        "100755" => Some(FileMode::Executable),
        "120000" => Some(FileMode::Symlink),
        "160000" => Some(FileMode::Gitlink),
        other => panic!("unexpected raw mode {other:?}"),
    }
}

/// A patch written by hand: the lines, each ended by a newline.
///
/// Each line is a string of its own, so that a context line of one space survives the formatters.
pub(crate) fn patch(lines: &[&str]) -> Vec<u8> {
    let mut patch = Vec::new();
    for line in lines {
        patch.extend_from_slice(line.as_bytes());
        patch.push(b'\n');
    }
    patch
}

/// The forbidden paths of a run with the built-in list only.
pub(crate) fn built_in_only() -> ForbiddenPaths {
    ForbiddenPaths::new::<[&str; 0]>([], [])
}

/// The normalized path `value`.
pub(crate) fn path(value: &str) -> RepoPath {
    RepoPath::new(value).expect("the path should normalize")
}

/// The side `value` with `mode`.
pub(crate) fn side(value: &str, mode: FileMode) -> FileSide {
    FileSide {
        path: path(value),
        mode,
    }
}
