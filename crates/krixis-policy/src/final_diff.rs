// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The final diff gate: section 7 of the specification, "Final Diff Gate".

use alloc::vec::Vec;
use core::fmt;

use krixis_core::gate::HardGateOutcome;

use crate::forbidden::{
    Denial, FORBIDDEN_CASE, ForbiddenPaths, ForbiddenPathsError, Override, PathVerdict,
};
use crate::glob::{Case, Pattern, PatternError};
use crate::patch::{ChangeKind, FileChange, FileMode, PatchError, parse_patch};
use crate::path::RepoPath;

/// How the intent's `allowed_paths` match: exactly, case included.
///
/// The forbidden lists fold case to fail closed, [`FORBIDDEN_CASE`]. The allowed list does not:
/// folding it would allow more paths, not fewer.
pub const ALLOWED_CASE: Case = Case::Sensitive;

/// The pattern of a `.git` segment at any depth, a file or a directory: Git internals at the root,
/// an embedded repository or a gitfile below it. It matches with [`FORBIDDEN_CASE`].
const GIT_DIRECTORY: &str = "**/.git/**";

/// Why the final diff gate fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FinalDiffFailure<'a> {
    /// The parser refuses the patch. No file of it is checked: the gate fails closed.
    Patch(PatchError),
    /// The patch changes no file.
    EmptyPatch,
    /// The intent's `allowed_paths` is empty: it denies every path.
    NoAllowedPaths,
    /// A pattern of the intent's `allowed_paths` breaks the glob syntax.
    InvalidAllowedPath {
        /// The position of the pattern in `allowed_paths`, from 0.
        index: usize,
        /// Why the pattern is invalid.
        source: PatternError,
    },
    /// The forbidden paths are invalid, so they deny every path.
    InvalidForbiddenPaths(&'a [ForbiddenPathsError]),
    /// A path of the patch is forbidden: an entry of the built-in list that no override lifts, or
    /// a pattern of the intent's `forbidden_paths`.
    Forbidden {
        /// The path.
        path: RepoPath,
        /// The entry or the pattern that denies it.
        denial: Denial<'a>,
    },
    /// A path of the patch matches no pattern of the intent's `allowed_paths`.
    OutsideAllowedPaths {
        /// The path.
        path: RepoPath,
    },
    /// A path of the patch has a `.git` segment, in any case, at any depth.
    GitDirectory {
        /// The path.
        path: RepoPath,
    },
    /// A side of the file is a symbolic link, mode `120000`: the patch creates, changes or
    /// deletes one.
    Symlink {
        /// The path of the symbolic link.
        path: RepoPath,
    },
    /// A side of the file is a gitlink, mode `160000`: the patch adds, moves or deletes a
    /// submodule, or changes its commit.
    Submodule {
        /// The path of the gitlink.
        path: RepoPath,
    },
    /// The file is executable, mode `100755`, after the change and not before it at the same
    /// path: a new file, a change of mode, or a rename or a copy.
    NewExecutable {
        /// The path of the executable.
        path: RepoPath,
    },
}

impl fmt::Display for FinalDiffFailure<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Patch(error) => write!(formatter, "the patch is refused: {error}"),
            Self::EmptyPatch => formatter.write_str("the patch changes no file"),
            Self::NoAllowedPaths => {
                formatter.write_str("the intent's allowed_paths is empty: it allows no path")
            }
            Self::InvalidAllowedPath { index, source } => write!(
                formatter,
                "pattern {index} of the intent's allowed_paths is invalid: {source}"
            ),
            Self::InvalidForbiddenPaths(errors) => {
                formatter.write_str("the forbidden paths are invalid")?;
                for error in *errors {
                    write!(formatter, "; {error}")?;
                }
                Ok(())
            }
            Self::Forbidden { path, denial } => {
                let path = path.as_str();
                match denial {
                    Denial::BuiltIn(pattern) => write!(
                        formatter,
                        "path {path:?} is forbidden by the built-in entry {:?}",
                        pattern.as_str()
                    ),
                    Denial::Intent(pattern) => write!(
                        formatter,
                        "path {path:?} is forbidden by the intent's pattern {:?}",
                        pattern.as_str()
                    ),
                    Denial::InvalidPolicy(_) => write!(
                        formatter,
                        "path {path:?} is forbidden: the forbidden paths are invalid"
                    ),
                    Denial::InvalidPath(error) => {
                        write!(formatter, "path {path:?} is invalid: {error}")
                    }
                }
            }
            Self::OutsideAllowedPaths { path } => write!(
                formatter,
                "path {:?} matches no pattern of the intent's allowed_paths",
                path.as_str()
            ),
            Self::GitDirectory { path } => {
                write!(formatter, "path {:?} has a `.git` segment", path.as_str())
            }
            Self::Symlink { path } => {
                write!(formatter, "path {:?} is a symbolic link", path.as_str())
            }
            Self::Submodule { path } => {
                write!(formatter, "path {:?} is a submodule", path.as_str())
            }
            Self::NewExecutable { path } => write!(
                formatter,
                "path {:?} becomes an executable file",
                path.as_str()
            ),
        }
    }
}

/// The verdict of the final diff gate on one patch.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct FinalDiffVerdict<'a> {
    files: Vec<FileChange>,
    failures: Vec<FinalDiffFailure<'a>>,
    overrides: Vec<&'a Override>,
}

impl<'a> FinalDiffVerdict<'a> {
    /// The outcome of the gate, for `PatchInfo.final_diff`: pass when no rule fails.
    #[must_use]
    pub const fn outcome(&self) -> HardGateOutcome {
        if self.failures.is_empty() {
            HardGateOutcome::Pass
        } else {
            HardGateOutcome::Fail
        }
    }

    /// The files of the patch, as the parser read them. Empty when the parser refuses the patch.
    #[must_use]
    pub fn files(&self) -> &[FileChange] {
        &self.files
    }

    /// Every reason why the gate fails, in a stable order: the patch and the policy first, then
    /// each file in the order of the patch. Empty when the gate passes.
    #[must_use]
    pub fn failures(&self) -> &[FinalDiffFailure<'a>] {
        &self.failures
    }

    /// The overrides that lifted a built-in forbidden entry for a path of the patch, each once, in
    /// the order of their first use. The run's Durable Object logs them.
    #[must_use]
    pub fn overrides(&self) -> &[&'a Override] {
        &self.overrides
    }
}

/// Checks `patch`, the output of `git diff --binary --full-index --no-renames` against the
/// baseline tree, against the intent's `allowed_paths` and the run's `forbidden` paths.
///
/// The gate fails, with every reason, when:
///
/// - the parser refuses the patch, or the patch changes no file;
/// - `allowed_paths` is empty or holds an invalid pattern, or the forbidden paths are invalid;
/// - a path on either side of a file, both sides of a rename or a copy, has a `.git` segment in
///   any case at any depth, is forbidden, or matches no pattern of `allowed_paths`;
/// - a side of a file is a symbolic link or a gitlink;
/// - a file becomes executable.
///
/// Forbidden wins over allowed: a path is checked against both lists, and a match in the
/// forbidden one fails the gate whatever the allowed one says. `allowed_paths` matches with
/// [`ALLOWED_CASE`]. An override lifts a built-in forbidden entry only: the path still needs
/// `allowed_paths`, and no override lifts the other rules.
pub fn check_final_diff<'a, P>(
    patch: &[u8],
    allowed_paths: P,
    forbidden: &'a ForbiddenPaths,
) -> FinalDiffVerdict<'a>
where
    P: IntoIterator,
    P::Item: AsRef<str>,
{
    let mut failures = Vec::new();
    let mut allowed = Vec::new();
    let mut patterns = 0_usize;
    for (index, pattern) in allowed_paths.into_iter().enumerate() {
        patterns += 1;
        match Pattern::new(pattern.as_ref()) {
            Ok(pattern) => allowed.push(pattern),
            Err(source) => failures.push(FinalDiffFailure::InvalidAllowedPath { index, source }),
        }
    }
    if patterns == 0 {
        failures.push(FinalDiffFailure::NoAllowedPaths);
    }
    if !forbidden.errors().is_empty() {
        failures.push(FinalDiffFailure::InvalidForbiddenPaths(forbidden.errors()));
    }
    let files = match parse_patch(patch) {
        Ok(files) if files.is_empty() => {
            failures.push(FinalDiffFailure::EmptyPatch);
            files
        }
        Ok(files) => files,
        Err(error) => {
            failures.push(FinalDiffFailure::Patch(error));
            Vec::new()
        }
    };

    // The pattern always parses. Were it not to, every path would count as inside `.git`.
    let git_directory = Pattern::new(GIT_DIRECTORY).ok();
    let mut overrides: Vec<&'a Override> = Vec::new();
    for file in &files {
        for path in file.paths() {
            if git_directory
                .as_ref()
                .is_none_or(|pattern| pattern.matches(path, FORBIDDEN_CASE))
            {
                failures.push(FinalDiffFailure::GitDirectory { path: path.clone() });
            }
            match forbidden.check(path) {
                PathVerdict::Allowed => {}
                PathVerdict::Overridden(lifts) => {
                    for lift in lifts {
                        if !overrides.iter().any(|used| core::ptr::eq(*used, lift)) {
                            overrides.push(lift);
                        }
                    }
                }
                // Reported once above, with every error.
                PathVerdict::Denied(Denial::InvalidPolicy(_)) => {}
                PathVerdict::Denied(denial) => failures.push(FinalDiffFailure::Forbidden {
                    path: path.clone(),
                    denial,
                }),
            }
            if !allowed
                .iter()
                .any(|pattern| pattern.matches(path, ALLOWED_CASE))
            {
                failures.push(FinalDiffFailure::OutsideAllowedPaths { path: path.clone() });
            }
        }
        check_modes(file, &mut failures);
    }
    FinalDiffVerdict {
        files,
        failures,
        overrides,
    }
}

/// Checks the modes of `file`: no symbolic link and no gitlink on either side, and no new
/// executable.
fn check_modes(file: &FileChange, failures: &mut Vec<FinalDiffFailure<'_>>) {
    if let Some(side) = file.sides().find(|side| side.mode == FileMode::Symlink) {
        failures.push(FinalDiffFailure::Symlink {
            path: side.path.clone(),
        });
    }
    if let Some(side) = file.sides().find(|side| side.mode == FileMode::Gitlink) {
        failures.push(FinalDiffFailure::Submodule {
            path: side.path.clone(),
        });
    }
    if let Some(new) = &file.new {
        let was_executable = file.kind == ChangeKind::Modified
            && file
                .old
                .as_ref()
                .is_some_and(|old| old.mode == FileMode::Executable);
        if new.mode == FileMode::Executable && !was_executable {
            failures.push(FinalDiffFailure::NewExecutable {
                path: new.path.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GIT_DIRECTORY, Pattern};

    #[test]
    fn the_git_directory_pattern_parses() {
        assert!(
            Pattern::new(GIT_DIRECTORY).is_ok(),
            "the pattern of `.git` should parse"
        );
    }
}
