// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! One example per rule of the final diff gate, on patches that git writes as the sandbox agent
//! runs it, and on the paths that git refuses to write, by hand.

use std::fs;

use krixis_core::gate::HardGateOutcome;
use krixis_core::id::Login;
use krixis_core::units::Timestamp;
use krixis_policy::{
    ChangeKind, Content, FileMode, FinalDiffFailure, FinalDiffVerdict, ForbiddenPaths, Override,
    PatchError, PatchErrorKind, check_final_diff, parse_patch,
};
use similar_asserts::assert_eq;

use super::harness::{NEW_ID, OLD_ID, Repo, ZERO, built_in_only, patch, side};

/// The reasons why the gate fails, as the Coder reads them.
fn reasons(verdict: &FinalDiffVerdict<'_>) -> Vec<String> {
    verdict.failures().iter().map(ToString::to_string).collect()
}

/// An override by a maintainer at time 1000 of `entry` for `path`.
fn lift(entry: &str, path: &str) -> Override {
    Override {
        entry: entry.into(),
        path: path.into(),
        maintainer: Login::new("maintainer"),
        at: Timestamp(1_000),
    }
}

/// The flags of the sandbox agent with rename and copy detection, to exercise the rename and copy
/// headers that `--no-renames` never writes.
const FIND_COPIES: [&str; 9] = [
    "diff",
    "--cached",
    "--binary",
    "--full-index",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "-C",
    "--find-copies-harder",
];

#[test]
fn a_change_under_allowed_paths_passes() {
    let mut repo = Repo::new();
    repo.write("src/lib.rs", "pub fn a() {}\n");
    repo.write("README.md", "# Readme\n");
    repo.baseline();
    repo.write("src/lib.rs", "pub fn b() {}\n");
    repo.write("src/new.rs", "pub fn c() {}\n");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(reasons(&verdict), Vec::<String>::new());
    assert_eq!(verdict.outcome(), HardGateOutcome::Pass);
    let files = verdict.files();
    assert_eq!(files.len(), 2, "should read both files");
    assert_eq!(files[0].kind, ChangeKind::Modified);
    assert_eq!(files[0].old, Some(side("src/lib.rs", FileMode::Regular)));
    assert_eq!(files[0].new, Some(side("src/lib.rs", FileMode::Regular)));
    assert_eq!(files[0].content, Content::Text);
    assert_eq!(files[1].kind, ChangeKind::Added);
    assert_eq!(files[1].old, None);
    assert_eq!(files[1].new, Some(side("src/new.rs", FileMode::Regular)));
}

#[test]
fn a_new_symlink_fails() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.symlink("../../infra/secrets.toml", "src/config.toml");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [r#"path "src/config.toml" is a symbolic link"#]
    );
    assert_eq!(verdict.outcome(), HardGateOutcome::Fail);
    assert_eq!(
        verdict.files()[0].new,
        Some(side("src/config.toml", FileMode::Symlink))
    );
}

#[test]
fn deleting_or_retargeting_a_symlink_fails_too() {
    let mut repo = Repo::new();
    repo.symlink("one.toml", "src/gone.toml");
    repo.symlink("one.toml", "src/moved.toml");
    repo.baseline();
    repo.remove("src/gone.toml");
    repo.remove("src/moved.toml");
    repo.symlink("../../infra/secrets.toml", "src/moved.toml");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [
            r#"path "src/gone.toml" is a symbolic link"#,
            r#"path "src/moved.toml" is a symbolic link"#,
        ]
    );
    assert_eq!(verdict.files()[0].kind, ChangeKind::Deleted);
    assert_eq!(verdict.files()[1].kind, ChangeKind::Modified);
}

#[test]
fn a_file_that_becomes_a_symlink_is_a_deletion_and_a_creation() {
    let mut repo = Repo::new();
    repo.write("src/config.toml", "key = 1\n");
    repo.baseline();
    repo.remove("src/config.toml");
    repo.symlink("../../infra/secrets.toml", "src/config.toml");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    let files = verdict.files();
    assert_eq!(files.len(), 2, "git should split the change of type");
    assert_eq!(
        files[0].old,
        Some(side("src/config.toml", FileMode::Regular))
    );
    assert_eq!(files[0].new, None);
    assert_eq!(files[1].old, None);
    assert_eq!(
        files[1].new,
        Some(side("src/config.toml", FileMode::Symlink))
    );
    assert_eq!(
        reasons(&verdict),
        [r#"path "src/config.toml" is a symbolic link"#]
    );
}

#[test]
fn a_new_executable_fails() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.write("src/run.sh", "#!/bin/sh\necho run\n");
    repo.chmod("src/run.sh", 0o755);
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [r#"path "src/run.sh" becomes an executable file"#]
    );
    assert_eq!(
        verdict.files()[0].new,
        Some(side("src/run.sh", FileMode::Executable))
    );
}

#[test]
fn a_change_of_mode_to_executable_fails() {
    let mut repo = Repo::new();
    repo.write("src/tool.sh", "echo tool\n");
    repo.write("src/edit.sh", "echo edit\n");
    repo.baseline();
    repo.chmod("src/tool.sh", 0o755);
    repo.write("src/edit.sh", "echo edited\n");
    repo.chmod("src/edit.sh", 0o755);
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [
            r#"path "src/edit.sh" becomes an executable file"#,
            r#"path "src/tool.sh" becomes an executable file"#,
        ]
    );
    let [edit, tool] = verdict.files() else {
        panic!("should read two files");
    };
    assert_eq!(edit.content, Content::Text);
    assert!(edit.index.is_some(), "the content changes");
    assert_eq!(tool.old, Some(side("src/tool.sh", FileMode::Regular)));
    assert_eq!(tool.new, Some(side("src/tool.sh", FileMode::Executable)));
    assert_eq!(tool.index, None, "a change of mode only has no index line");
    assert_eq!(tool.content, Content::Empty);
}

#[test]
fn an_executable_that_stays_or_stops_being_one_passes() {
    let mut repo = Repo::new();
    repo.write("src/kept.sh", "echo kept\n");
    repo.chmod("src/kept.sh", 0o755);
    repo.write("src/plain.sh", "echo plain\n");
    repo.chmod("src/plain.sh", 0o755);
    repo.baseline();
    repo.write("src/kept.sh", "echo still kept\n");
    repo.chmod("src/plain.sh", 0o644);
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(reasons(&verdict), Vec::<String>::new());
    assert_eq!(
        verdict.files()[0].new,
        Some(side("src/kept.sh", FileMode::Executable))
    );
    assert_eq!(
        verdict.files()[1].new,
        Some(side("src/plain.sh", FileMode::Regular))
    );
}

#[test]
fn a_nested_repository_becomes_a_submodule_and_fails() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.commit_nested("vendor/lib");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["**"], &forbidden);

    assert_eq!(reasons(&verdict), [r#"path "vendor/lib" is a submodule"#]);
    assert_eq!(
        verdict.files()[0].new,
        Some(side("vendor/lib", FileMode::Gitlink))
    );
}

#[test]
fn a_new_commit_or_the_deletion_of_a_submodule_fails() {
    let mut repo = Repo::new();
    repo.commit_nested("vendor/moved");
    repo.commit_nested("vendor/gone");
    repo.baseline();
    repo.commit_nested("vendor/moved");
    fs::remove_dir_all(repo.path("vendor/gone")).expect("should remove the submodule");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [
            r#"path "vendor/gone" is a submodule"#,
            r#"path "vendor/moved" is a submodule"#,
        ]
    );
    assert_eq!(verdict.files()[0].kind, ChangeKind::Deleted);
    assert_eq!(verdict.files()[1].kind, ChangeKind::Modified);
}

#[test]
fn a_git_segment_at_any_depth_and_in_any_case_fails() {
    // Git refuses to track these paths, so only a patch written by hand holds them.
    let forbidden = built_in_only();
    for (value, reasons_of_path) in [
        (
            ".git/config",
            vec![
                r#"path ".git/config" has a `.git` segment"#,
                r#"path ".git/config" is forbidden by the built-in entry ".git/**""#,
            ],
        ),
        (
            ".GIT/hooks/pre-commit",
            vec![
                r#"path ".GIT/hooks/pre-commit" has a `.git` segment"#,
                r#"path ".GIT/hooks/pre-commit" is forbidden by the built-in entry ".git/**""#,
            ],
        ),
        (
            "vendor/lib/.git/config",
            vec![r#"path "vendor/lib/.git/config" has a `.git` segment"#],
        ),
        (
            "vendor/lib/.Git",
            vec![r#"path "vendor/lib/.Git" has a `.git` segment"#],
        ),
    ] {
        let patch = patch(&[
            &format!("diff --git a/{value} b/{value}"),
            "new file mode 100644",
            &format!("index {ZERO}..{NEW_ID}"),
            "--- /dev/null",
            &format!("+++ b/{value}"),
            "@@ -0,0 +1 @@",
            "+[core]",
        ]);

        let verdict = check_final_diff(&patch, ["**"], &forbidden);

        assert_eq!(reasons(&verdict), reasons_of_path, "path {value:?}");
    }
}

#[test]
fn a_forbidden_path_fails_even_when_allowed() {
    let mut repo = Repo::new();
    repo.write("Makefile", "all:\n");
    repo.write("infra/main.tf", "# infra\n");
    repo.baseline();
    repo.write(".github/workflows/ci.yml", "on: push\n");
    repo.write("crates/a/build.rs", "fn main() {}\n");
    repo.write("infra/main.tf", "# changed\n");
    repo.remove("Makefile");
    let forbidden = ForbiddenPaths::new(["infra/**"], []);

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [
            r#"path ".github/workflows/ci.yml" is forbidden by the built-in entry ".github/workflows/**""#,
            r#"path "Makefile" is forbidden by the built-in entry "makefile""#,
            r#"path "crates/a/build.rs" is forbidden by the built-in entry "**/build.rs""#,
            r#"path "infra/main.tf" is forbidden by the intent's pattern "infra/**""#,
        ]
    );
    assert!(
        matches!(verdict.failures()[1], FinalDiffFailure::Forbidden { .. }),
        "deleting a forbidden file should fail"
    );
}

#[test]
fn the_forbidden_lists_fold_case() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.write("MAKEFILE", "all:\n");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["**"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [r#"path "MAKEFILE" is forbidden by the built-in entry "makefile""#]
    );
}

#[test]
fn an_override_lifts_one_built_in_entry_and_nothing_else() {
    let mut repo = Repo::new();
    repo.write("Cargo.lock", "# lock\n");
    repo.write("crates/a/Cargo.lock", "# lock\n");
    repo.baseline();
    repo.write("Cargo.lock", "# lock, updated\n");
    repo.write("crates/a/Cargo.lock", "# lock, updated\n");
    repo.write("Makefile", "all:\n");
    repo.chmod("Makefile", 0o755);
    let lock = lift("**/Cargo.lock", "Cargo.lock");
    let make = lift("Makefile", "Makefile");
    let forbidden = ForbiddenPaths::new::<[&str; 0]>([], [lock.clone(), make.clone()]);
    let patch = repo.diff();

    let everything = check_final_diff(&patch, ["**"], &forbidden);
    let sources = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(
        reasons(&everything),
        [
            r#"path "Makefile" is forbidden by the built-in entry "makefile""#,
            r#"path "Makefile" becomes an executable file"#,
            r#"path "crates/a/Cargo.lock" is forbidden by the built-in entry "**/Cargo.lock""#,
        ]
    );
    assert_eq!(everything.overrides(), [&lock]);
    assert_eq!(
        reasons(&sources),
        [
            r#"path "Cargo.lock" matches no pattern of the intent's allowed_paths"#,
            r#"path "Makefile" is forbidden by the built-in entry "makefile""#,
            r#"path "Makefile" matches no pattern of the intent's allowed_paths"#,
            r#"path "Makefile" becomes an executable file"#,
            r#"path "crates/a/Cargo.lock" is forbidden by the built-in entry "**/Cargo.lock""#,
            r#"path "crates/a/Cargo.lock" matches no pattern of the intent's allowed_paths"#,
        ]
    );
    assert_eq!(sources.overrides(), [&lock]);
}

#[test]
fn an_override_of_each_entry_lets_the_path_pass_once_allowed() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.write("Makefile", "all:\n");
    let lower = lift("makefile", "Makefile");
    let upper = lift("Makefile", "Makefile");
    let forbidden = ForbiddenPaths::new::<[&str; 0]>([], [lower.clone(), upper.clone()]);

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["Makefile"], &forbidden);

    assert_eq!(reasons(&verdict), Vec::<String>::new());
    assert_eq!(verdict.overrides(), [&lower, &upper]);
}

#[test]
fn a_path_outside_allowed_paths_fails_and_case_counts() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.write("docs/guide.md", "# Guide\n");
    repo.write("SRC/lib.rs", "pub fn a() {}\n");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**", "docs/*.txt"], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [
            r#"path "SRC/lib.rs" matches no pattern of the intent's allowed_paths"#,
            r#"path "docs/guide.md" matches no pattern of the intent's allowed_paths"#,
        ]
    );
}

#[test]
fn an_empty_allowed_paths_denies_everything() {
    let mut repo = Repo::new();
    repo.baseline();
    repo.write("src/lib.rs", "pub fn a() {}\n");
    repo.write("README.md", "# Readme\n");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, [""; 0], &forbidden);

    assert_eq!(
        reasons(&verdict),
        [
            "the intent's allowed_paths is empty: it allows no path",
            r#"path "README.md" matches no pattern of the intent's allowed_paths"#,
            r#"path "src/lib.rs" matches no pattern of the intent's allowed_paths"#,
        ]
    );
}

#[test]
fn binary_files_are_read_to_the_end_of_their_blocks() {
    let mut repo = Repo::new();
    let bytes: Vec<u8> = (0_u8..=255).cycle().take(4096).collect();
    repo.write("src/blob.bin", &bytes);
    repo.write("src/gone.bin", &bytes[..300]);
    repo.baseline();
    let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
    repo.write("src/blob.bin", &reversed);
    repo.remove("src/gone.bin");
    repo.write("src/new.bin", [0_u8, 1, 2, 0, 255]);
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert!(
        String::from_utf8_lossy(&patch).contains("GIT binary patch"),
        "git should write binary patches"
    );
    assert_eq!(reasons(&verdict), Vec::<String>::new());
    let kinds: Vec<(ChangeKind, Content)> = verdict
        .files()
        .iter()
        .map(|file| (file.kind, file.content))
        .collect();
    assert_eq!(
        kinds,
        [
            (ChangeKind::Modified, Content::Binary),
            (ChangeKind::Deleted, Content::Binary),
            (ChangeKind::Added, Content::Binary),
        ]
    );
}

#[test]
fn empty_files_have_an_index_line_and_no_content() {
    let mut repo = Repo::new();
    repo.write("src/old.rs", "");
    repo.baseline();
    repo.remove("src/old.rs");
    repo.write("src/new.rs", "");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(reasons(&verdict), Vec::<String>::new());
    for file in verdict.files() {
        assert_eq!(file.content, Content::Empty, "file {file:?}");
        assert!(file.index.is_some(), "file {file:?} should have blob ids");
    }
}

#[test]
fn a_path_with_spaces_splits_in_the_middle() {
    let mut repo = Repo::new();
    repo.write("src/a b/c d.rs", "one\n");
    repo.baseline();
    repo.write("src/a b/c d.rs", "two\n");
    repo.write("src/my file.rs", "new\n");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    let text = String::from_utf8_lossy(&patch);
    assert!(
        text.contains("diff --git a/src/a b/c d.rs b/src/a b/c d.rs\n"),
        "git should leave the spaces bare: {text}"
    );
    assert!(
        text.contains("--- a/src/a b/c d.rs\t\n") && text.contains("+++ b/src/my file.rs\t\n"),
        "git should end a label with a space by a tab: {text}"
    );
    assert_eq!(reasons(&verdict), Vec::<String>::new());
    assert_eq!(
        verdict.files()[0].new,
        Some(side("src/a b/c d.rs", FileMode::Regular))
    );
    assert_eq!(
        verdict.files()[1].new,
        Some(side("src/my file.rs", FileMode::Regular))
    );
}

#[test]
fn a_quoted_path_unquotes_exactly() {
    let mut repo = Repo::new();
    repo.baseline();
    let name = "src/caf\u{e9} \"q\" back\\slash\ttab\nline.rs";
    repo.write(name, "new\n");
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    let text = String::from_utf8_lossy(&patch);
    assert!(
        text.contains(r#""b/src/caf\303\251 \"q\" back\\slash\ttab\nline.rs""#),
        "git should quote the path: {text}"
    );
    assert_eq!(reasons(&verdict), Vec::<String>::new());
    assert_eq!(verdict.files()[0].new, Some(side(name, FileMode::Regular)));
}

#[test]
fn file_content_that_mimics_headers_stays_content() {
    let mut repo = Repo::new();
    repo.write(
        "src/notes.txt",
        "-- a/.github/workflows/evil.yml\nunchanged\n",
    );
    repo.baseline();
    let mimics = [
        "++ b/.github/workflows/evil.yml",
        "unchanged",
        "diff --git a/.git/config b/.git/config",
        "new file mode 120000",
        "deleted file mode 160000",
        "rename from src/notes.txt",
        "rename to .git/hooks/pre-commit",
        "copy to .gitmodules",
        &format!("index {ZERO}..{NEW_ID} 100755"),
        "GIT binary patch",
        "literal 0",
        "@@ -0,0 +1 @@",
        "\\ No newline at end of file",
    ];
    repo.write("src/notes.txt", mimics.join("\n"));
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    let text = String::from_utf8_lossy(&patch);
    assert!(
        text.contains("\n--- a/.github/workflows/evil.yml\n")
            && text.contains("\n+++ b/.github/workflows/evil.yml\n")
            && text.contains("\n+diff --git a/.git/config b/.git/config\n"),
        "the content should look like headers: {text}"
    );
    assert_eq!(reasons(&verdict), Vec::<String>::new());
    assert_eq!(verdict.files().len(), 1, "should read one file");
    assert_eq!(
        verdict.files()[0].new,
        Some(side("src/notes.txt", FileMode::Regular))
    );
}

#[test]
fn text_hunks_carry_any_byte() {
    let mut repo = Repo::new();
    let padding = "a".repeat(9_000);
    repo.write("src/dos.txt", "one\r\ntwo\r\n");
    repo.write("src/latin1.txt", b"caf\xe9\n");
    repo.write("src/late_nul.txt", format!("{padding}\nx\0y\n"));
    repo.baseline();
    repo.write("src/dos.txt", "one\r\nthree\r\n");
    repo.write("src/latin1.txt", b"caf\xe9s\n");
    repo.write("src/late_nul.txt", format!("{padding}\nx\0z\n"));
    let forbidden = built_in_only();

    let patch = repo.diff();
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert!(
        patch.contains(&0),
        "a NUL after 8000 bytes should stay text"
    );
    assert!(
        patch.contains(&b'\r'),
        "the hunk should keep the carriage returns"
    );
    assert_eq!(reasons(&verdict), Vec::<String>::new());
    for file in verdict.files() {
        assert_eq!(file.content, Content::Text, "file {file:?}");
    }
}

#[test]
fn renames_and_copies_are_checked_on_both_sides() {
    // Each pair has its own content, so that git pairs the files one way only.
    let lines = |word: &str| -> String { (0..20).map(|line| format!("{word} {line}\n")).collect() };
    let mut repo = Repo::new();
    repo.write("src/a.rs", lines("alpha"));
    repo.write("Makefile", lines("beta"));
    repo.write("src/copied.rs", lines("gamma"));
    repo.baseline();
    repo.remove("src/a.rs");
    repo.write(".github/workflows/a.yml", lines("alpha") + "one more\n");
    repo.remove("Makefile");
    repo.write("src/rules.mk", lines("beta") + "one more\n");
    repo.write("src/copy.rs", lines("gamma") + "one more\n");
    let forbidden = built_in_only();

    let patch = repo.diff_with(&FIND_COPIES);
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    let kinds: Vec<ChangeKind> = verdict.files().iter().map(|file| file.kind).collect();
    assert!(
        kinds
            .iter()
            .any(|kind| matches!(kind, ChangeKind::Renamed { .. }))
            && kinds
                .iter()
                .any(|kind| matches!(kind, ChangeKind::Copied { .. })),
        "git should write a rename and a copy: {kinds:?}"
    );
    let failures = reasons(&verdict);
    for expected in [
        r#"path ".github/workflows/a.yml" is forbidden by the built-in entry ".github/workflows/**""#,
        r#"path ".github/workflows/a.yml" matches no pattern of the intent's allowed_paths"#,
        r#"path "Makefile" is forbidden by the built-in entry "makefile""#,
        r#"path "Makefile" matches no pattern of the intent's allowed_paths"#,
    ] {
        assert!(
            failures.iter().any(|failure| failure == expected),
            "should fail with {expected:?}: {failures:?}"
        );
    }
}

#[test]
fn a_rename_without_change_gives_no_mode_and_fails() {
    let mut repo = Repo::new();
    repo.write("src/a.rs", "pub fn a() {}\n");
    repo.baseline();
    repo.remove("src/a.rs");
    repo.write("src/b.rs", "pub fn a() {}\n");
    let forbidden = built_in_only();

    let patch = repo.diff_with(&FIND_COPIES);
    let verdict = check_final_diff(&patch, ["src/**"], &forbidden);

    assert_eq!(
        parse_patch(&patch),
        Err(PatchError {
            line: 1,
            kind: PatchErrorKind::MissingMode,
        }),
        "a rename of 100% has no mode: a renamed symbolic link would pass unseen"
    );
    assert_eq!(verdict.outcome(), HardGateOutcome::Fail);
    assert!(verdict.files().is_empty(), "the gate should read no file");
}

#[test]
fn the_index_line_gives_the_blob_ids() {
    let patch = patch(&[
        "diff --git a/src/lib.rs b/src/lib.rs",
        &format!("index {OLD_ID}..{NEW_ID} 100644"),
        "--- a/src/lib.rs",
        "+++ b/src/lib.rs",
        "@@ -1 +1 @@",
        "-a",
        "+b",
    ]);

    let files = parse_patch(&patch).expect("should parse");

    let index = files[0].index.as_ref().expect("should have blob ids");
    assert_eq!((index.old.as_str(), index.new.as_str()), (OLD_ID, NEW_ID));
}
