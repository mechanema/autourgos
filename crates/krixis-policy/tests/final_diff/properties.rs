// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Property tests of the parser and of the gate.
//!
//! The patches are written from generated files by a writer that follows git-diff(1), "Generating
//! patch text with -p", and the quoting of `core.quotePath` in git-config(1). Real git checks the
//! parser on generated file names too, with fewer cases: each case runs git.

use std::collections::BTreeSet;

use krixis_core::gate::HardGateOutcome;
use krixis_policy::{
    BUILT_IN_FORBIDDEN_PATHS, BlobIds, Case, ChangeKind, Content, FileChange, FileMode,
    FinalDiffFailure, PatchError, PatchErrorKind, Pattern, check_final_diff, parse_patch,
};
use proptest::prelude::{BoxedStrategy, Just, ProptestConfig, Strategy, any};
use proptest::sample::{Index, select};
use proptest::{collection, prop_assert, prop_assert_eq, prop_assume, prop_oneof, proptest};

use super::harness::{Repo, ZERO, built_in_only, path, side};

/// How a generated file changes.
#[derive(Debug, Clone, Copy)]
enum Change {
    Added(FileMode),
    Deleted(FileMode),
    Modified(FileMode),
    ModeOnly(FileMode, FileMode),
}

/// A generated file: its path, its change, and the lines of its content.
#[derive(Debug, Clone)]
struct Generated {
    path: String,
    change: Change,
    lines: Vec<String>,
}

/// A patch written from generated files, with the files that the parser must read, and the
/// indexes, from 0, of its lines of hunks.
struct Written {
    patch: Vec<u8>,
    expected: Vec<FileChange>,
    hunk_lines: Vec<usize>,
}

/// One of the four modes.
fn mode() -> BoxedStrategy<FileMode> {
    select(vec![
        FileMode::Regular,
        FileMode::Executable,
        FileMode::Symlink,
        FileMode::Gitlink,
    ])
    .boxed()
}

/// A change with its modes. A change of mode keeps the type of the file, as git writes it.
fn change() -> BoxedStrategy<Change> {
    prop_oneof![
        mode().prop_map(Change::Added),
        mode().prop_map(Change::Deleted),
        mode().prop_map(Change::Modified),
        Just(Change::ModeOnly(FileMode::Regular, FileMode::Executable)),
        Just(Change::ModeOnly(FileMode::Executable, FileMode::Regular)),
    ]
    .boxed()
}

/// A segment of a path, with the bytes that git quotes: controls, `"`, `\`, DEL and non-ASCII.
fn segment() -> BoxedStrategy<String> {
    "[a-c0-9 ._\t\n\"\\\\\u{1}\u{7f}é-]{1,6}"
        .prop_filter("a normalized path has no `.` or `..` segment", |segment| {
            segment != "." && segment != ".."
        })
        .boxed()
}

/// A normalized path.
fn generated_path() -> BoxedStrategy<String> {
    collection::vec(segment(), 1..4)
        .prop_map(|segments| segments.join("/"))
        .boxed()
}

/// A line of content: often one that looks like a header.
fn content_line() -> BoxedStrategy<String> {
    prop_oneof![
        select(vec![
            "diff --git a/.git/config b/.git/config",
            "-- a/.github/workflows/ci.yml",
            "++ b/.github/workflows/ci.yml",
            "--- a/x",
            "+++ b/x",
            "new file mode 120000",
            "deleted file mode 160000",
            "rename from x",
            "rename to .git/hooks/pre-commit",
            "index 0000000000000000000000000000000000000000..1111111111111111111111111111111111111111 100755",
            "@@ -0,0 +1,99 @@",
            "GIT binary patch",
            "literal 5",
            "\\ No newline at end of file",
            "",
        ])
        .prop_map(String::from),
        "[ -~]{0,12}",
    ]
    .boxed()
}

/// Files with distinct paths.
fn generated_files() -> BoxedStrategy<Vec<Generated>> {
    collection::vec(
        (
            generated_path(),
            change(),
            collection::vec(content_line(), 0..4),
        ),
        1..5,
    )
    .prop_map(|files| {
        let mut seen = BTreeSet::new();
        files
            .into_iter()
            .filter(|(path, _, _)| seen.insert(path.clone()))
            .map(|(path, change, lines)| Generated {
                path,
                change,
                lines,
            })
            .collect()
    })
    .boxed()
}

/// `prefix` and `path` as git writes them: bare, or quoted with C escapes and octal.
fn quoted(prefix: &str, path: &str) -> String {
    let needs_quote = |byte: u8| byte < 0x20 || byte == b'"' || byte == b'\\' || byte >= 0x7f;
    let whole = format!("{prefix}{path}");
    if !whole.bytes().any(needs_quote) {
        return whole;
    }
    let mut out = String::from("\"");
    for byte in whole.bytes() {
        match byte {
            0x07 => out.push_str("\\a"),
            0x08 => out.push_str("\\b"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            0x0b => out.push_str("\\v"),
            0x0c => out.push_str("\\f"),
            b'\r' => out.push_str("\\r"),
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            other if needs_quote(other) => out.push_str(&format!("\\{other:03o}")),
            other => out.push(char::from(other)),
        }
    }
    out.push('"');
    out
}

/// The `---` or `+++` label of `path`: a tab follows it when it holds a space.
fn label(prefix: &str, path: &str) -> String {
    let label = quoted(prefix, path);
    if label.contains(' ') {
        format!("{label}\t")
    } else {
        label
    }
}

/// A range of a hunk header: the count is left out when it is one.
fn range(start: usize, count: usize) -> String {
    if count == 1 {
        start.to_string()
    } else {
        format!("{start},{count}")
    }
}

/// Writes the patch of `files`.
fn write(files: &[Generated]) -> Written {
    let mut lines: Vec<String> = Vec::new();
    let mut expected = Vec::new();
    let mut hunk_lines = Vec::new();
    let mut hunk = |lines: &mut Vec<String>, header: String, body: Vec<String>| {
        lines.push(header);
        for line in body {
            hunk_lines.push(lines.len());
            lines.push(line);
        }
    };
    for (position, file) in files.iter().enumerate() {
        let old_id = format!("{:040x}", 2 * position + 1);
        let new_id = format!("{:040x}", 2 * position + 2);
        let count = file.lines.len();
        lines.push(format!(
            "diff --git {} {}",
            quoted("a/", &file.path),
            quoted("b/", &file.path)
        ));
        let ids = |old: &str, new: &str| {
            Some(BlobIds {
                old: old.to_owned(),
                new: new.to_owned(),
            })
        };
        let content = if count == 0 {
            Content::Empty
        } else {
            Content::Text
        };
        let changed = match file.change {
            Change::Added(mode) => {
                lines.push(format!("new file mode {mode}"));
                lines.push(format!("index {ZERO}..{new_id}"));
                if count > 0 {
                    lines.push("--- /dev/null".into());
                    lines.push(format!("+++ {}", label("b/", &file.path)));
                    let body = file.lines.iter().map(|line| format!("+{line}")).collect();
                    hunk(&mut lines, format!("@@ -0,0 +{} @@", range(1, count)), body);
                }
                FileChange {
                    kind: ChangeKind::Added,
                    old: None,
                    new: Some(side(&file.path, mode)),
                    index: ids(ZERO, &new_id),
                    content,
                }
            }
            Change::Deleted(mode) => {
                lines.push(format!("deleted file mode {mode}"));
                lines.push(format!("index {old_id}..{ZERO}"));
                if count > 0 {
                    lines.push(format!("--- {}", label("a/", &file.path)));
                    lines.push("+++ /dev/null".into());
                    let body = file.lines.iter().map(|line| format!("-{line}")).collect();
                    hunk(&mut lines, format!("@@ -{} +0,0 @@", range(1, count)), body);
                }
                FileChange {
                    kind: ChangeKind::Deleted,
                    old: Some(side(&file.path, mode)),
                    new: None,
                    index: ids(&old_id, ZERO),
                    content,
                }
            }
            Change::Modified(mode) => {
                lines.push(format!("index {old_id}..{new_id} {mode}"));
                lines.push(format!("--- {}", label("a/", &file.path)));
                lines.push(format!("+++ {}", label("b/", &file.path)));
                let mut body: Vec<String> =
                    file.lines.iter().map(|line| format!(" {line}")).collect();
                body.push("+added".into());
                hunk(
                    &mut lines,
                    format!("@@ -{} +{} @@", range(1, count), range(1, count + 1)),
                    body,
                );
                FileChange {
                    kind: ChangeKind::Modified,
                    old: Some(side(&file.path, mode)),
                    new: Some(side(&file.path, mode)),
                    index: ids(&old_id, &new_id),
                    content: Content::Text,
                }
            }
            Change::ModeOnly(old, new) => {
                lines.push(format!("old mode {old}"));
                lines.push(format!("new mode {new}"));
                FileChange {
                    kind: ChangeKind::Modified,
                    old: Some(side(&file.path, old)),
                    new: Some(side(&file.path, new)),
                    index: None,
                    content: Content::Empty,
                }
            }
        };
        expected.push(changed);
    }
    let mut patch = Vec::new();
    for line in &lines {
        patch.extend_from_slice(line.as_bytes());
        patch.push(b'\n');
    }
    Written {
        patch,
        expected,
        hunk_lines,
    }
}

/// The patch of `lines`, without the line at `skipped`.
fn without_line(patch: &[u8], skipped: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    for (at, line) in patch.split_inclusive(|byte| *byte == b'\n').enumerate() {
        if at != skipped {
            kept.extend_from_slice(line);
        }
    }
    kept
}

/// The paths of the failures that `pick` picks, as strings.
fn failed_paths(
    failures: &[FinalDiffFailure<'_>],
    pick: impl Fn(&FinalDiffFailure<'_>) -> Option<String>,
) -> BTreeSet<String> {
    failures.iter().filter_map(pick).collect()
}

/// A pattern of `allowed_paths` over the alphabet of the generated paths.
fn allowed_pattern() -> BoxedStrategy<String> {
    prop_oneof![
        select(vec!["**", "*", "a*/**", "*/*", "**/b*", "?/**", "a/**"]).prop_map(String::from),
        "[abc]{1,2}(/\\*)?",
    ]
    .boxed()
}

/// A name of a file for real git: lowercase only, since the file system of the tests may ignore
/// case, with the bytes that git quotes.
fn git_name() -> BoxedStrategy<String> {
    "[a-c \t\n\"\\\\é]{1,8}".boxed()
}

proptest! {
    #[test]
    fn parsing_never_panics(bytes in collection::vec(any::<u8>(), 0..512)) {
        let _ = parse_patch(&bytes);
    }

    #[test]
    fn a_written_patch_parses_back(files in generated_files()) {
        let written = write(&files);

        prop_assert_eq!(parse_patch(&written.patch), Ok(written.expected));
    }

    #[test]
    fn a_mutated_patch_never_panics(files in generated_files(), at in any::<Index>(), byte in any::<u8>()) {
        let mut patch = write(&files).patch;
        let at = at.index(patch.len());
        patch[at] = byte;

        let _ = parse_patch(&patch);
    }

    #[test]
    fn dropping_a_line_of_a_hunk_fails(files in generated_files(), at in any::<Index>()) {
        let written = write(&files);
        prop_assume!(!written.hunk_lines.is_empty());
        let skipped = written.hunk_lines[at.index(written.hunk_lines.len())];

        let result = parse_patch(&without_line(&written.patch, skipped));

        prop_assert!(
            matches!(result, Err(PatchError { kind: PatchErrorKind::HunkCounts, .. })),
            "dropping line {} should break the counts, got {:?}", skipped, result
        );
    }

    #[test]
    fn an_empty_allowed_paths_denies_every_path(files in generated_files()) {
        let written = write(&files);
        let forbidden = built_in_only();

        let verdict = check_final_diff(&written.patch, [""; 0], &forbidden);

        let outside = failed_paths(verdict.failures(), |failure| match failure {
            FinalDiffFailure::OutsideAllowedPaths { path } => Some(path.as_str().to_owned()),
            _ => None,
        });
        let all: BTreeSet<String> = files.iter().map(|file| file.path.clone()).collect();
        prop_assert_eq!(outside, all);
        prop_assert!(verdict.failures().contains(&FinalDiffFailure::NoAllowedPaths));
        prop_assert_eq!(verdict.outcome(), HardGateOutcome::Fail);
    }

    #[test]
    fn a_path_is_outside_when_no_allowed_pattern_matches_it_exactly(
        files in generated_files(),
        allowed in collection::vec(allowed_pattern(), 1..4),
    ) {
        let written = write(&files);
        let forbidden = built_in_only();
        let patterns: Vec<Pattern> = allowed
            .iter()
            .map(|pattern| Pattern::new(pattern).expect("the pattern should parse"))
            .collect();

        let verdict = check_final_diff(&written.patch, &allowed, &forbidden);

        let outside = failed_paths(verdict.failures(), |failure| match failure {
            FinalDiffFailure::OutsideAllowedPaths { path } => Some(path.as_str().to_owned()),
            _ => None,
        });
        let expected: BTreeSet<String> = files
            .iter()
            .filter(|file| {
                !patterns
                    .iter()
                    .any(|pattern| pattern.matches(&path(&file.path), Case::Sensitive))
            })
            .map(|file| file.path.clone())
            .collect();
        prop_assert_eq!(outside, expected);
    }

    #[test]
    fn the_mode_rules_follow_the_modes(files in generated_files()) {
        let written = write(&files);
        let forbidden = built_in_only();

        let verdict = check_final_diff(&written.patch, ["**"], &forbidden);

        let failures = verdict.failures();
        let with_side = |wanted: FileMode| -> BTreeSet<String> {
            files
                .iter()
                .filter(|file| match file.change {
                    Change::Added(mode) | Change::Deleted(mode) | Change::Modified(mode) => {
                        mode == wanted
                    }
                    Change::ModeOnly(old, new) => old == wanted || new == wanted,
                })
                .map(|file| file.path.clone())
                .collect()
        };
        let new_executables: BTreeSet<String> = files
            .iter()
            .filter(|file| {
                matches!(
                    file.change,
                    Change::Added(FileMode::Executable)
                        | Change::ModeOnly(_, FileMode::Executable)
                )
            })
            .map(|file| file.path.clone())
            .collect();
        prop_assert_eq!(
            failed_paths(failures, |failure| match failure {
                FinalDiffFailure::Symlink { path } => Some(path.as_str().to_owned()),
                _ => None,
            }),
            with_side(FileMode::Symlink)
        );
        prop_assert_eq!(
            failed_paths(failures, |failure| match failure {
                FinalDiffFailure::Submodule { path } => Some(path.as_str().to_owned()),
                _ => None,
            }),
            with_side(FileMode::Gitlink)
        );
        prop_assert_eq!(
            failed_paths(failures, |failure| match failure {
                FinalDiffFailure::NewExecutable { path } => Some(path.as_str().to_owned()),
                _ => None,
            }),
            new_executables
        );
    }

    #[test]
    fn a_git_segment_at_any_depth_and_in_any_case_fails(
        before in collection::vec("[a-c]{1,3}", 0..3),
        after in collection::vec("[a-c]{1,3}", 0..3),
        name in "[gG][iI][tT]",
    ) {
        let value = [before, vec![format!(".{name}")], after].concat().join("/");
        let written = write(&[Generated {
            path: value.clone(),
            change: Change::Added(FileMode::Regular),
            lines: vec!["[core]".into()],
        }]);
        let forbidden = built_in_only();

        let verdict = check_final_diff(&written.patch, ["**"], &forbidden);

        prop_assert!(
            verdict
                .failures()
                .contains(&FinalDiffFailure::GitDirectory { path: path(&value) }),
            "path {:?} should fail: {:?}", value, verdict.failures()
        );
    }

    #[test]
    fn forbidden_wins_over_allowed(
        before in collection::vec("[a-c]{1,3}", 0..3),
        entry in select(BUILT_IN_FORBIDDEN_PATHS.to_vec()),
    ) {
        // The file name of the entry, under a directory when the entry matches at any depth.
        let value = match entry.strip_prefix("**/") {
            Some(name) => [before, vec![name.to_owned()]].concat().join("/"),
            None => entry.replace("**", "x"),
        };
        let written = write(&[Generated {
            path: value.clone(),
            change: Change::Added(FileMode::Regular),
            lines: vec!["x".into()],
        }]);
        let forbidden = built_in_only();

        let verdict = check_final_diff(&written.patch, ["**", value.as_str()], &forbidden);

        prop_assert!(
            verdict.failures().iter().any(|failure| matches!(
                failure,
                FinalDiffFailure::Forbidden { path: denied, .. } if denied.as_str() == value
            )),
            "path {:?} should be forbidden: {:?}", value, verdict.failures()
        );
        prop_assert_eq!(verdict.outcome(), HardGateOutcome::Fail);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn real_git_names_parse_back(names in collection::btree_set(git_name(), 1..4)) {
        let mut repo = Repo::new();
        for name in &names {
            repo.write(&format!("d/{name}"), "old\n");
        }
        repo.baseline();
        for name in &names {
            repo.write(&format!("d/{name}"), "new\n");
            repo.write(&format!("d/{name}~"), "added\n");
        }

        // `Repo::diff` checks the files of the parser against `git diff --raw -z`.
        let patch = repo.diff();

        let files = parse_patch(&patch).expect("the parser should read the patch of git");
        prop_assert_eq!(files.len(), 2 * names.len());
    }
}
