// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The fail-closed rules: an invalid pattern or override denies every path, and so does a path that
//! does not normalize.

use krixis_core::id::Login;
use krixis_policy::{
    Denial, ForbiddenPaths, ForbiddenPathsError, Override, OverrideError, PathError, PathVerdict,
    Pattern, PatternError, RepoPath,
};
use similar_asserts::assert_eq;

use super::harness::{lift, path};

/// Paths that the built-in list alone allows.
const ALLOWED: [&str; 3] = ["src/lib.rs", "README.md", "docs/guide/index.md"];

/// Asserts that `forbidden` denies every path of [`ALLOWED`] with its errors.
fn denies_everything(forbidden: &ForbiddenPaths) {
    assert!(
        !forbidden.errors().is_empty(),
        "the check should hold an error"
    );
    for value in ALLOWED {
        assert_eq!(
            forbidden.check(&path(value)),
            PathVerdict::Denied(Denial::InvalidPolicy(forbidden.errors())),
            "path {value:?} should be denied"
        );
        assert_eq!(
            forbidden.check_str(value),
            PathVerdict::Denied(Denial::InvalidPolicy(forbidden.errors())),
            "path {value:?} should be denied as a string too"
        );
    }
}

#[test]
fn the_allowed_paths_are_allowed_by_a_valid_policy() {
    let forbidden = ForbiddenPaths::new(["infra/**"], [lift("**/Cargo.lock", "Cargo.lock")]);
    for value in ALLOWED {
        assert_eq!(forbidden.check(&path(value)), PathVerdict::Allowed);
    }
}

#[test]
fn each_invalid_pattern_is_rejected() {
    let cases = [
        ("", PatternError::Empty),
        (
            "/infra/**",
            PatternError::Absolute {
                pattern: "/infra/**".into(),
            },
        ),
        (
            "infra//x",
            PatternError::EmptySegment {
                pattern: "infra//x".into(),
            },
        ),
        (
            "infra/",
            PatternError::EmptySegment {
                pattern: "infra/".into(),
            },
        ),
        (
            "./infra/**",
            PatternError::DotSegment {
                pattern: "./infra/**".into(),
            },
        ),
        (
            "src/../infra/**",
            PatternError::DotSegment {
                pattern: "src/../infra/**".into(),
            },
        ),
        (
            "**.rs",
            PatternError::DoubleStar {
                pattern: "**.rs".into(),
            },
        ),
        (
            "a/***",
            PatternError::DoubleStar {
                pattern: "a/***".into(),
            },
        ),
        (
            "a/b**/c",
            PatternError::DoubleStar {
                pattern: "a/b**/c".into(),
            },
        ),
    ];
    for (pattern, error) in cases {
        assert_eq!(
            Pattern::new(pattern),
            Err(error.clone()),
            "pattern {pattern:?}"
        );

        let forbidden = ForbiddenPaths::new(["infra/**", pattern], []);
        assert_eq!(
            forbidden.errors(),
            [ForbiddenPathsError::IntentPattern {
                index: 1,
                source: error,
            }],
            "pattern {pattern:?}"
        );
        denies_everything(&forbidden);
    }
}

#[test]
fn every_invalid_pattern_is_reported() {
    let forbidden = ForbiddenPaths::new(["/a", "b/**", "", "c//d"], []);
    let indexes: Vec<usize> = forbidden
        .errors()
        .iter()
        .filter_map(|error| match error {
            ForbiddenPathsError::IntentPattern { index, .. } => Some(*index),
            _ => None,
        })
        .collect();
    assert_eq!(indexes, [0, 2, 3]);
    denies_everything(&forbidden);
}

#[test]
fn each_invalid_override_is_rejected() {
    let duplicate = lift("**/Cargo.lock", "Cargo.lock");
    let cases: [(Override, OverrideError); 9] = [
        (
            lift("Cargo.lock", "Cargo.lock"),
            OverrideError::UnknownEntry {
                entry: "Cargo.lock".into(),
            },
        ),
        (
            lift("infra/**", "infra/main.tf"),
            OverrideError::UnknownEntry {
                entry: "infra/**".into(),
            },
        ),
        (
            Override {
                maintainer: Login::new(" "),
                ..lift("**/Cargo.lock", "Cargo.lock")
            },
            OverrideError::NoMaintainer,
        ),
        (
            lift("**/Cargo.lock", "**/Cargo.lock"),
            OverrideError::Wildcard {
                path: "**/Cargo.lock".into(),
            },
        ),
        (
            lift("**/Cargo.lock", "/Cargo.lock"),
            OverrideError::Path(PathError::Absolute {
                path: "/Cargo.lock".into(),
            }),
        ),
        (
            lift("**/Cargo.lock", "../Cargo.lock"),
            OverrideError::Path(PathError::Escape {
                path: "../Cargo.lock".into(),
            }),
        ),
        (
            lift("**/Cargo.lock", "./Cargo.lock"),
            OverrideError::NotNormalized {
                path: "./Cargo.lock".into(),
                normalized: "Cargo.lock".into(),
            },
        ),
        (
            lift("Makefile", "src/Makefile"),
            OverrideError::Unmatched {
                entry: "Makefile".into(),
                path: "src/Makefile".into(),
            },
        ),
        (
            duplicate.clone(),
            OverrideError::Duplicate {
                entry: "**/Cargo.lock".into(),
                path: "Cargo.lock".into(),
            },
        ),
    ];
    for (request, error) in cases {
        let forbidden = ForbiddenPaths::new::<[&str; 0]>([], [duplicate.clone(), request]);
        assert_eq!(
            forbidden.errors(),
            [ForbiddenPathsError::Override {
                index: 1,
                source: error,
            }],
        );
        denies_everything(&forbidden);
        // The valid override does not lift its path either.
        assert!(forbidden.check(&path("Cargo.lock")).is_denied());
    }
}

#[test]
fn a_path_that_does_not_normalize_is_denied() {
    let forbidden = ForbiddenPaths::new::<[&str; 0]>([], []);
    let cases = [
        ("", PathError::Empty { path: "".into() }),
        (
            "/etc/passwd",
            PathError::Absolute {
                path: "/etc/passwd".into(),
            },
        ),
        (
            "src//lib.rs",
            PathError::EmptySegment {
                path: "src//lib.rs".into(),
            },
        ),
        (
            "src/../../x",
            PathError::Escape {
                path: "src/../../x".into(),
            },
        ),
    ];
    for (value, error) in cases {
        assert_eq!(RepoPath::new(value), Err(error.clone()), "path {value:?}");
        assert_eq!(
            forbidden.check_str(value),
            PathVerdict::Denied(Denial::InvalidPath(error)),
            "path {value:?}"
        );
    }
}
