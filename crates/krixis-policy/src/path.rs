// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Path normalization: section 7 of the specification, "Final Diff Gate" and "Forbidden Paths".

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// A path that does not normalize to a file of the repository.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PathError {
    /// The path is empty, or names the repository root itself, such as `.` or `a/..`.
    #[error("path {path:?} names no file of the repository")]
    Empty {
        /// The path as given.
        path: String,
    },
    /// The path starts with `/`.
    #[error("path {path:?} is absolute")]
    Absolute {
        /// The path as given.
        path: String,
    },
    /// The path has an empty segment: two `/` in a row, or a `/` at the end.
    #[error("path {path:?} has an empty segment")]
    EmptySegment {
        /// The path as given.
        path: String,
    },
    /// A `..` segment goes above the repository root.
    #[error("path {path:?} escapes the repository root")]
    Escape {
        /// The path as given.
        path: String,
    },
}

/// A normalized path of a file, relative to the repository root.
///
/// It is not empty, has `/` as separator, and every segment is a name: no empty segment, no `.`
/// and no `..`. [`RepoPath::new`] builds it from a path as git or a tool call gives it.
///
/// The normalization is lexical: it reads no file system, so it does not resolve symlinks. The
/// final diff gate rejects symlinks on its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoPath(String);

impl RepoPath {
    /// Normalizes `path`.
    ///
    /// - A `.` segment is dropped: `./src/./lib.rs` is `src/lib.rs`.
    /// - A `..` segment drops the segment before it: `src/api/../../infra/x` is `infra/x`.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] when `path` is empty or names the repository root, starts with `/`,
    /// has an empty segment, or has a `..` segment with no segment before it to drop.
    pub fn new(path: &str) -> Result<Self, PathError> {
        if path.starts_with('/') {
            return Err(PathError::Absolute { path: path.into() });
        }
        let mut segments: Vec<&str> = Vec::new();
        for segment in path.split('/') {
            match segment {
                "" if path.is_empty() => return Err(PathError::Empty { path: path.into() }),
                "" => return Err(PathError::EmptySegment { path: path.into() }),
                "." => {}
                ".." => {
                    if segments.pop().is_none() {
                        return Err(PathError::Escape { path: path.into() });
                    }
                }
                name => segments.push(name),
            }
        }
        if segments.is_empty() {
            return Err(PathError::Empty { path: path.into() });
        }
        Ok(Self(segments.join("/")))
    }

    /// The normalized path.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The segments of the path, from the root.
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for RepoPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{PathError, RepoPath};

    fn normalized(path: &str) -> String {
        RepoPath::new(path)
            .expect("the path should normalize")
            .as_str()
            .into()
    }

    #[test]
    fn folds_dot_segments() {
        assert_eq!(normalized("./src/./lib.rs"), "src/lib.rs");
    }

    #[test]
    fn resolves_dot_dot_inside_the_root() {
        assert_eq!(normalized("src/api/../../infra/x"), "infra/x");
    }

    #[test]
    fn rejects_each_invalid_form() {
        let cases = [
            ("", PathError::Empty { path: "".into() }),
            (".", PathError::Empty { path: ".".into() }),
            (
                "a/..",
                PathError::Empty {
                    path: "a/..".into(),
                },
            ),
            (
                "/etc/passwd",
                PathError::Absolute {
                    path: "/etc/passwd".into(),
                },
            ),
            (
                "a//b",
                PathError::EmptySegment {
                    path: "a//b".into(),
                },
            ),
            ("a/", PathError::EmptySegment { path: "a/".into() }),
            (
                "../x",
                PathError::Escape {
                    path: "../x".into(),
                },
            ),
            (
                "a/../../x",
                PathError::Escape {
                    path: "a/../../x".into(),
                },
            ),
        ];
        for (path, error) in cases {
            assert_eq!(RepoPath::new(path), Err(error), "path {path:?}");
        }
    }
}
