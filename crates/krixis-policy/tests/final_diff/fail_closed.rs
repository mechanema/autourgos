// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The fail-closed rules: every patch that git would not write fails the gate, at the line where
//! it departs from git, and so do an empty patch and an invalid policy.

use krixis_core::gate::HardGateOutcome;
use krixis_policy::{
    FinalDiffFailure, ForbiddenPaths, PatchError, PatchErrorKind, PathError, PatternError,
    check_final_diff, parse_patch,
};
use similar_asserts::assert_eq;

use super::harness::{NEW_ID, OLD_ID, ZERO, built_in_only, patch};

/// The `index` line of a change of content of a regular file.
fn index() -> String {
    format!("index {OLD_ID}..{NEW_ID} 100644")
}

/// A valid section that changes `src/lib.rs`: seven lines.
fn change(path: &str) -> Vec<String> {
    vec![
        format!("diff --git a/{path} b/{path}"),
        index(),
        format!("--- a/{path}"),
        format!("+++ b/{path}"),
        "@@ -1 +1 @@".into(),
        "-a".into(),
        "+b".into(),
    ]
}

/// `lines` with `replacement` instead of the line at `at`, from 0.
fn replaced(lines: &[String], at: usize, replacement: &str) -> Vec<String> {
    let mut lines = lines.to_vec();
    lines[at] = replacement.into();
    lines
}

/// The patch of `lines`.
fn joined(lines: &[String]) -> Vec<u8> {
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    patch(&lines)
}

/// Asserts that the parser refuses `patch` at `line` with `kind`, and that the gate fails on it
/// with that error and reads no file.
fn refused(name: &str, patch: &[u8], line: usize, kind: PatchErrorKind) {
    let error = PatchError { line, kind };
    assert_eq!(parse_patch(patch), Err(error.clone()), "case {name}");
    let forbidden = built_in_only();
    let verdict = check_final_diff(patch, ["**"], &forbidden);
    assert_eq!(verdict.outcome(), HardGateOutcome::Fail, "case {name}");
    assert_eq!(
        verdict.failures(),
        [FinalDiffFailure::Patch(error)],
        "case {name}"
    );
    assert!(
        verdict.files().is_empty(),
        "case {name}: the gate should read no file"
    );
}

#[test]
fn the_valid_section_of_these_cases_parses() {
    let files = parse_patch(&joined(&change("src/lib.rs"))).expect("should parse");

    assert_eq!(files.len(), 1, "should read one file");
}

#[test]
fn lines_outside_a_section_are_refused() {
    let valid = change("src/lib.rs");
    let leading: Vec<String> = ["From 1234 Mon Sep 17 00:00:00 2001".into()]
        .into_iter()
        .chain(valid.clone())
        .collect();
    let traditional: Vec<String> = ["--- a/x", "+++ b/x", "@@ -0,0 +1 @@", "+x"]
        .into_iter()
        .map(String::from)
        .chain(valid.clone())
        .collect();
    let trailing: Vec<String> = valid.iter().cloned().chain(["garbage".into()]).collect();
    let between: Vec<String> = valid
        .iter()
        .cloned()
        .chain(["".into()])
        .chain(change("src/main.rs"))
        .collect();

    refused(
        "leading line",
        &joined(&leading),
        1,
        PatchErrorKind::Unrecognized,
    );
    refused(
        "traditional patch",
        &joined(&traditional),
        1,
        PatchErrorKind::OutOfPlace("---"),
    );
    refused(
        "trailing line",
        &joined(&trailing),
        8,
        PatchErrorKind::Unrecognized,
    );
    refused(
        "empty line between sections",
        &joined(&between),
        8,
        PatchErrorKind::Unrecognized,
    );
    refused(
        "combined diff",
        &patch(&["diff --cc src/lib.rs"]),
        1,
        PatchErrorKind::Unsupported("diff --cc"),
    );
}

#[test]
fn headers_out_of_their_place_are_refused() {
    let valid = change("src/lib.rs");
    let cases = [
        (
            "new file mode after index",
            [&valid[..2], &["new file mode 100644".into()]].concat(),
            3,
            PatchErrorKind::OutOfPlace("new file mode"),
        ),
        (
            "new mode without old mode",
            replaced(&valid, 1, "new mode 100755"),
            2,
            PatchErrorKind::OutOfPlace("new mode"),
        ),
        (
            "old mode without new mode",
            [&valid[..1], &["old mode 100644".into()], &valid[1..]].concat(),
            3,
            PatchErrorKind::Expected("new mode"),
        ),
        (
            "similarity without rename",
            [&valid[..1], &["similarity index 90%".into()], &valid[1..]].concat(),
            3,
            PatchErrorKind::Expected("rename from"),
        ),
        (
            "rename without similarity",
            [&valid[..1], &["rename from src/lib.rs".into()], &valid[1..]].concat(),
            2,
            PatchErrorKind::OutOfPlace("rename from"),
        ),
        (
            "index twice",
            [&valid[..2], &valid[1..]].concat(),
            3,
            PatchErrorKind::OutOfPlace("index"),
        ),
        (
            "dissimilarity",
            replaced(&valid, 1, "dissimilarity index 80%"),
            2,
            PatchErrorKind::Unsupported("dissimilarity index"),
        ),
        (
            "binary files differ",
            [
                &valid[..2],
                &["Binary files a/src/lib.rs and b/src/lib.rs differ".into()],
            ]
            .concat(),
            3,
            PatchErrorKind::Unsupported("Binary files"),
        ),
        (
            "unknown header",
            replaced(&valid, 1, "mode change 100644 => 100755"),
            2,
            PatchErrorKind::Unrecognized,
        ),
        (
            "similarity on a new file",
            vec![
                "diff --git a/x b/x".into(),
                "new file mode 100644".into(),
                "similarity index 100%".into(),
            ],
            3,
            PatchErrorKind::OutOfPlace("similarity index"),
        ),
        (
            "similarity above 100",
            vec![
                "diff --git a/a b/b".into(),
                "similarity index 101%".into(),
                "rename from a".into(),
                "rename to b".into(),
            ],
            2,
            PatchErrorKind::BadSimilarity,
        ),
    ];
    for (name, lines, line, kind) in cases {
        refused(name, &joined(&lines), line, kind);
    }
}

#[test]
fn paths_that_git_would_not_write_are_refused() {
    let cases = [
        (
            "NUL byte",
            "diff --git a/x\0 b/x\0",
            PatchErrorKind::NulByte,
        ),
        (
            "escaped NUL",
            r#"diff --git "a/x\000" "b/x\000""#,
            PatchErrorKind::NulByte,
        ),
        (
            "non-UTF-8",
            r#"diff --git "a/\377" "b/\377""#,
            PatchErrorKind::NonUtf8Path,
        ),
        (
            "unknown escape",
            r#"diff --git "a/x\q" "b/x\q""#,
            PatchErrorKind::BadQuoting,
        ),
        (
            "no closing quote",
            r#"diff --git "a/x b/x"#,
            PatchErrorKind::BadQuoting,
        ),
        (
            "needless quotes",
            r#"diff --git "a/x" "b/x""#,
            PatchErrorKind::NonCanonicalPath,
        ),
        (
            "octal escape of a letter",
            r#"diff --git "a/\101" "b/\101""#,
            PatchErrorKind::NonCanonicalPath,
        ),
        (
            "octal escape of a tab",
            r#"diff --git "a/x\011" "b/x\011""#,
            PatchErrorKind::NonCanonicalPath,
        ),
        (
            "bare tab",
            "diff --git a/x\ty b/x\ty",
            PatchErrorKind::NonCanonicalPath,
        ),
        (
            "bare UTF-8, as core.quotePath=false writes it",
            "diff --git a/caf\u{e9} b/caf\u{e9}",
            PatchErrorKind::NonCanonicalPath,
        ),
        (
            "no prefix, as diff.noprefix writes it",
            "diff --git src/x src/x",
            PatchErrorKind::WrongPrefix("a/"),
        ),
        (
            "mnemonic prefix",
            "diff --git c/src/x w/src/x",
            PatchErrorKind::WrongPrefix("a/"),
        ),
        (
            "two paths with no rename",
            "diff --git a/x b/y",
            PatchErrorKind::PathMismatch {
                header: "diff --git",
            },
        ),
        (
            "two paths with spaces with no rename",
            "diff --git a/x b/y b/x b/z",
            PatchErrorKind::PathMismatch {
                header: "diff --git",
            },
        ),
        (
            "paths of unequal length",
            "diff --git a/x b/xy",
            PatchErrorKind::AmbiguousPaths,
        ),
        (
            "one quoted path, one bare",
            r#"diff --git "a/x\ty" b/x"#,
            PatchErrorKind::PathMismatch {
                header: "diff --git",
            },
        ),
        (
            "absolute path",
            "diff --git a//etc/passwd b//etc/passwd",
            PatchErrorKind::InvalidPath(PathError::Absolute {
                path: "/etc/passwd".into(),
            }),
        ),
        (
            "escape of the root",
            "diff --git a/../x b/../x",
            PatchErrorKind::InvalidPath(PathError::Escape {
                path: "../x".into(),
            }),
        ),
        (
            "empty segment",
            "diff --git a/x//y b/x//y",
            PatchErrorKind::InvalidPath(PathError::EmptySegment {
                path: "x//y".into(),
            }),
        ),
        (
            "dot segment",
            "diff --git a/src/./x b/src/./x",
            PatchErrorKind::NotNormalized {
                path: "src/./x".into(),
            },
        ),
        (
            "dot dot inside the root",
            "diff --git a/src/../x b/src/../x",
            PatchErrorKind::NotNormalized {
                path: "src/../x".into(),
            },
        ),
    ];
    for (name, first, kind) in cases {
        let patch = patch(&[
            first,
            "new file mode 100644",
            &format!("index {ZERO}..{NEW_ID}"),
        ]);
        refused(name, &patch, 1, kind);
    }
}

#[test]
fn a_rename_must_name_the_paths_of_its_diff_line() {
    let rename = |first: &str, from: &str, to: &str| {
        patch(&[
            first,
            "similarity index 90%",
            from,
            to,
            &format!("index {OLD_ID}..{NEW_ID} 100644"),
        ])
    };

    let content = ["--- a/my x\t", "+++ b/my y\t", "@@ -1 +1 @@", "-a", "+b"]
        .map(|line| line.as_bytes().to_vec());
    let valid = parse_patch(
        &[
            rename(
                "diff --git a/my x b/my y",
                "rename from my x",
                "rename to my y",
            ),
            content.join(&b'\n'),
            b"\n".to_vec(),
        ]
        .concat(),
    )
    .expect("a rename should parse");

    assert_eq!(valid.len(), 1, "should read one file");
    refused(
        "rename with blobs that differ and no content",
        &rename("diff --git a/x b/y", "rename from x", "rename to y"),
        5,
        PatchErrorKind::MissingContent,
    );
    refused(
        "rename to another path",
        &rename("diff --git a/x b/y", "rename from x", "rename to z"),
        1,
        PatchErrorKind::PathMismatch {
            header: "diff --git",
        },
    );
    refused(
        "copy without copy to",
        &rename("diff --git a/x b/y", "copy from x", "rename to y"),
        4,
        PatchErrorKind::Expected("copy to"),
    );
    refused(
        "quoted rename that git leaves bare",
        &rename("diff --git a/x b/y", r#"rename from "x""#, "rename to y"),
        3,
        PatchErrorKind::NonCanonicalPath,
    );
}

#[test]
fn modes_and_blob_ids_that_contradict_each_other_are_refused() {
    let added = |mode: &str, index: &str| {
        joined(&[
            "diff --git a/x b/x".into(),
            format!("new file mode {mode}"),
            index.into(),
        ])
    };
    let modified = |headers: &[&str]| {
        let mut lines = vec!["diff --git a/x b/x".to_owned()];
        lines.extend(headers.iter().map(|header| (*header).to_owned()));
        joined(&lines)
    };
    let cases = [
        (
            "mode on the index line of a new file",
            added("100644", &format!("index {ZERO}..{NEW_ID} 100755")),
            3,
            PatchErrorKind::ConflictingModes,
        ),
        (
            "old mode equal to new mode",
            modified(&["old mode 100644", "new mode 100644"]),
            3,
            PatchErrorKind::ConflictingModes,
        ),
        (
            "mode on the index line of a change of mode",
            modified(&[
                "old mode 100644",
                "new mode 100755",
                &format!("index {OLD_ID}..{NEW_ID} 100755"),
            ]),
            4,
            PatchErrorKind::ConflictingModes,
        ),
        (
            "unknown mode",
            added("100664", &format!("index {ZERO}..{NEW_ID}")),
            2,
            PatchErrorKind::UnknownMode(0o100_664),
        ),
        (
            "tree mode",
            added("040000", &format!("index {ZERO}..{NEW_ID}")),
            2,
            PatchErrorKind::UnknownMode(0o40_000),
        ),
        (
            "short mode",
            added("10644", &format!("index {ZERO}..{NEW_ID}")),
            2,
            PatchErrorKind::BadMode,
        ),
        (
            "carriage return",
            added("100644\r", &format!("index {ZERO}..{NEW_ID}")),
            2,
            PatchErrorKind::BadMode,
        ),
        (
            "no mode at all",
            modified(&[]),
            1,
            PatchErrorKind::MissingMode,
        ),
        (
            "index without mode and no mode header",
            modified(&[&format!("index {OLD_ID}..{NEW_ID}")]),
            1,
            PatchErrorKind::MissingMode,
        ),
        (
            "abbreviated index",
            modified(&["index 1111111..2222222 100644"]),
            2,
            PatchErrorKind::BadIndex,
        ),
        (
            "object names of different lengths",
            modified(&[&format!("index {OLD_ID}..{NEW_ID}{NEW_ID} 100644")]),
            2,
            PatchErrorKind::BadIndex,
        ),
        (
            "uppercase object name",
            modified(&[&format!("index {OLD_ID}..{} 100644", "A".repeat(40))]),
            2,
            PatchErrorKind::BadIndex,
        ),
        (
            "equal object names",
            modified(&[&format!("index {OLD_ID}..{OLD_ID} 100644")]),
            2,
            PatchErrorKind::BadIndex,
        ),
        (
            "a new file with an old blob",
            added("100644", &format!("index {OLD_ID}..{NEW_ID}")),
            3,
            PatchErrorKind::BadIndex,
        ),
        (
            "a changed file with no new blob",
            modified(&[&format!("index {OLD_ID}..{ZERO} 100644")]),
            2,
            PatchErrorKind::BadIndex,
        ),
        (
            "a change of content cut after its index line",
            modified(&[&format!("index {OLD_ID}..{NEW_ID} 100644")]),
            2,
            PatchErrorKind::MissingContent,
        ),
        (
            "a change of mode and content cut after its index line",
            modified(&[
                "old mode 100644",
                "new mode 100755",
                &format!("index {OLD_ID}..{NEW_ID}"),
            ]),
            4,
            PatchErrorKind::MissingContent,
        ),
        (
            "content without index",
            modified(&[
                "old mode 100644",
                "new mode 100755",
                "--- a/x",
                "+++ b/x",
                "@@ -1 +1 @@",
                "-a",
                "+b",
            ]),
            1,
            PatchErrorKind::MissingIndex,
        ),
    ];
    for (name, patch, line, kind) in cases {
        refused(name, &patch, line, kind);
    }
}

#[test]
fn labels_that_disagree_with_the_section_are_refused() {
    let valid = change("src/lib.rs");
    let spaced = change("src/my lib.rs");
    let cases = [
        (
            "--- names another file",
            replaced(&valid, 2, "--- a/src/other.rs"),
            3,
            "---",
        ),
        (
            "+++ deletes a changed file",
            replaced(&valid, 3, "+++ /dev/null"),
            4,
            "+++",
        ),
        (
            "--- without the tab of a path with a space",
            spaced.clone(),
            3,
            "---",
        ),
        (
            "--- of a new file names a path",
            vec![
                "diff --git a/x b/x".into(),
                "new file mode 100644".into(),
                format!("index {ZERO}..{NEW_ID}"),
                "--- a/x".into(),
            ],
            4,
            "---",
        ),
    ];
    for (name, lines, line, header) in cases {
        refused(
            name,
            &joined(&lines),
            line,
            PatchErrorKind::PathMismatch { header },
        );
    }
    let tabbed = replaced(
        &replaced(&spaced, 2, "--- a/src/my lib.rs\t"),
        3,
        "+++ b/src/my lib.rs\t",
    );
    assert!(
        parse_patch(&joined(&tabbed)).is_ok(),
        "the labels of a path with a space end with a tab"
    );
}

#[test]
fn hunks_whose_lines_do_not_add_up_are_refused() {
    let valid = change("src/lib.rs");
    let cases = [
        (
            "hunk cut by the next section",
            [
                &replaced(&valid, 4, "@@ -1,2 +1,2 @@")[..],
                &change("src/main.rs"),
            ]
            .concat(),
            8,
            PatchErrorKind::HunkCounts,
        ),
        (
            "patch cut inside a hunk",
            replaced(&valid, 4, "@@ -1,2 +1 @@"),
            7,
            PatchErrorKind::HunkCounts,
        ),
        (
            "one line too many",
            [&valid[..], &["+c".into()]].concat(),
            8,
            PatchErrorKind::HunkCounts,
        ),
        (
            "a context line where only additions are left",
            [&valid[..5], &["+b".into(), " c".into()]].concat(),
            7,
            PatchErrorKind::HunkCounts,
        ),
        (
            "empty line inside a hunk",
            [
                &replaced(&valid, 4, "@@ -1,2 +1,2 @@")[..5],
                &[" a".into(), String::new(), "-b".into(), "+c".into()],
            ]
            .concat(),
            7,
            PatchErrorKind::HunkCounts,
        ),
        (
            "marker at the start of a hunk",
            [
                &valid[..5],
                &["\\ No newline at end of file".into()],
                &valid[5..],
            ]
            .concat(),
            6,
            PatchErrorKind::HunkCounts,
        ),
        (
            "another marker",
            [&valid[..6], &["\\ no newline".into()], &valid[6..]].concat(),
            7,
            PatchErrorKind::HunkCounts,
        ),
        (
            "two markers",
            [
                &valid[..],
                &[
                    "\\ No newline at end of file".into(),
                    "\\ No newline at end of file".into(),
                ],
            ]
            .concat(),
            9,
            PatchErrorKind::HunkCounts,
        ),
        (
            "no hunk after the labels",
            valid[..4].to_vec(),
            5,
            PatchErrorKind::NoHunk,
        ),
        (
            "hunk header with no closing @@",
            replaced(&valid, 4, "@@ -1 +1"),
            5,
            PatchErrorKind::BadHunkHeader,
        ),
        (
            "hunk header that counts no line",
            replaced(&valid, 4, "@@ -0,0 +0,0 @@"),
            5,
            PatchErrorKind::BadHunkHeader,
        ),
        (
            "hunk header with a sign",
            replaced(&valid, 4, "@@ -+1 +1 @@"),
            5,
            PatchErrorKind::BadHunkHeader,
        ),
    ];
    for (name, lines, line, kind) in cases {
        refused(name, &joined(&lines), line, kind);
    }
    let marked = [&valid[..], &["\\ No newline at end of file".into()]].concat();
    assert!(
        parse_patch(&joined(&marked)).is_ok(),
        "a marker may follow the last line of a hunk"
    );
}

#[test]
fn malformed_binary_patches_are_refused() {
    let header = [
        "diff --git a/x.bin b/x.bin".to_owned(),
        format!("index {OLD_ID}..{NEW_ID} 100644"),
        "GIT binary patch".to_owned(),
    ];
    let block = ["literal 1".to_owned(), "A00000".to_owned(), String::new()];
    let valid = [&header[..], &block, &block].concat();
    let cases = [
        (
            "one block only",
            [&header[..], &block].concat(),
            6,
            PatchErrorKind::BadBinary,
        ),
        (
            "no data",
            [&header[..], &["literal 0".into(), String::new()], &block].concat(),
            5,
            PatchErrorKind::BadBinary,
        ),
        (
            "unknown block",
            [&header[..], &["raw 1".into()]].concat(),
            4,
            PatchErrorKind::BadBinary,
        ),
        (
            "length that disagrees with the data",
            replaced(&valid, 4, "B0000000000"),
            5,
            PatchErrorKind::BadBinary,
        ),
        (
            "character outside the alphabet",
            replaced(&valid, 4, "A0000\""),
            5,
            PatchErrorKind::BadBinary,
        ),
        (
            "no empty line between the blocks",
            [&header[..], &block[..2], &block].concat(),
            6,
            PatchErrorKind::BadBinary,
        ),
        (
            "a line after the blocks",
            [&valid[..], &["A00000".into()]].concat(),
            10,
            PatchErrorKind::Unrecognized,
        ),
        (
            "labels before the binary patch",
            [
                &header[..2],
                &["--- a/x.bin".into(), "+++ b/x.bin".into()],
                &header[2..],
            ]
            .concat(),
            5,
            PatchErrorKind::NoHunk,
        ),
    ];
    assert!(
        parse_patch(&joined(&valid)).is_ok(),
        "the valid binary patch should parse"
    );
    for (name, lines, line, kind) in cases {
        refused(name, &joined(&lines), line, kind);
    }
}

#[test]
fn a_path_in_two_sections_is_refused_but_a_change_of_type() {
    let added = |path: &str, mode: &str| {
        vec![
            format!("diff --git a/{path} b/{path}"),
            format!("new file mode {mode}"),
            format!("index {ZERO}..{NEW_ID}"),
        ]
    };
    let deleted = |path: &str, mode: &str| {
        vec![
            format!("diff --git a/{path} b/{path}"),
            format!("deleted file mode {mode}"),
            format!("index {OLD_ID}..{ZERO}"),
        ]
    };
    let type_change = [deleted("x", "100644"), added("x", "120000")].concat();
    let cases = [
        ("two changes", [change("x"), change("x")].concat(), 8),
        (
            "deletion and creation of the same type",
            [deleted("x", "100644"), added("x", "100755")].concat(),
            4,
        ),
        (
            "creation before deletion",
            [added("x", "120000"), deleted("x", "100644")].concat(),
            4,
        ),
        (
            "change of type, then a third section",
            [type_change.clone(), change("x")].concat(),
            7,
        ),
        (
            "change of type apart",
            [deleted("x", "100644"), change("y"), added("x", "120000")].concat(),
            11,
        ),
    ];

    assert_eq!(
        parse_patch(&joined(&type_change)).map(|files| files.len()),
        Ok(2),
        "a change of type is a deletion then a creation"
    );
    for (name, lines, line) in cases {
        refused(
            name,
            &joined(&lines),
            line,
            PatchErrorKind::DuplicatePath { path: "x".into() },
        );
    }
}

#[test]
fn a_cut_patch_is_refused() {
    let mut cut = joined(&change("src/lib.rs"));
    cut.pop();

    refused("no final newline", &cut, 7, PatchErrorKind::MissingNewline);
    refused(
        "NUL in a header",
        &patch(&["diff --git a/x b/x", "new file mode 100644\0"]),
        2,
        PatchErrorKind::NulByte,
    );
}

#[test]
fn an_empty_patch_fails_the_gate() {
    let forbidden = built_in_only();

    let verdict = check_final_diff(b"", ["**"], &forbidden);

    assert_eq!(parse_patch(b""), Ok(Vec::new()));
    assert_eq!(verdict.failures(), [FinalDiffFailure::EmptyPatch]);
    assert_eq!(verdict.outcome(), HardGateOutcome::Fail);
}

#[test]
fn an_invalid_policy_fails_the_gate() {
    let valid = joined(&change("src/lib.rs"));
    let built_in = built_in_only();
    let invalid_forbidden = ForbiddenPaths::new(["/infra/**"], []);

    let allowed = check_final_diff(&valid, ["src/**", "/src/**"], &built_in);
    let forbidden = check_final_diff(&valid, ["src/**"], &invalid_forbidden);

    assert_eq!(
        allowed.failures(),
        [FinalDiffFailure::InvalidAllowedPath {
            index: 1,
            source: PatternError::Absolute {
                pattern: "/src/**".into(),
            },
        }]
    );
    assert_eq!(
        forbidden.failures(),
        [FinalDiffFailure::InvalidForbiddenPaths(
            invalid_forbidden.errors()
        )]
    );
    assert_eq!(forbidden.outcome(), HardGateOutcome::Fail);
}
