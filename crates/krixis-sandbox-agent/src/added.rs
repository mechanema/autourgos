// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The lines that a patch adds: what the secret scan reads.
//!
//! `SEC-01` asks whether the patch adds a hard-coded secret. A secret that the managed repository
//! already holds would fail every run, so the scan reads the added lines only, never the context
//! or the removed lines.
//!
//! The patch is the one that `git diff --cached --binary --full-index --no-renames` writes against
//! the baseline tree ([`crate::diff`]). The reader takes each hunk by the counts of its
//! `@@ -a,b +c,d @@` header, so file content that looks like a header stays content, and it keeps
//! the line number of each added line in the new file. It fails closed on anything else: a line it
//! does not expect, a rename or a copy, which `--no-renames` never writes, or a hunk whose lines do
//! not add up to its counts.
//!
//! A `GIT binary patch` is compressed: no scanner reads its content. A binary file that the patch
//! creates or changes is refused, with a reason. A deleted binary file adds nothing.
//!
//! The added lines go into one text, one run of consecutive lines after the other, with an empty
//! line before each run: a rule that spans lines never joins two files, or two distant parts of a
//! file. [`AddedLines::locate`] maps a line of the text back to its file and its line.

use crate::protocol::RefusedFile;

/// Why the reader refuses a patch. Each line number counts from 1.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatchError {
    /// The patch does not end with a newline: it was cut.
    #[error("the patch does not end with a newline")]
    MissingNewline,
    /// A line where a file must start.
    #[error("line {0}: expected `diff --git`")]
    NotADiff(usize),
    /// The two paths of `diff --git` differ, or do not split in the middle.
    #[error("line {0}: the two paths of `diff --git` are not the same file")]
    Paths(usize),
    /// A rename or a copy, which `git diff --no-renames` never writes.
    #[error("line {0}: a rename or a copy, which `git diff --no-renames` never writes")]
    Rename(usize),
    /// `Binary files ... differ`, which `git diff --binary` never writes.
    #[error("line {0}: `Binary files ... differ`, which `git diff --binary` never writes")]
    BinaryWithoutData(usize),
    /// A `---` line that no `+++` line follows.
    #[error("line {0}: expected `+++` after `---`")]
    MissingNewPath(usize),
    /// A hunk header that does not parse, or `---` and `+++` with no hunk.
    #[error("line {0}: expected a hunk header `@@ -a,b +c,d @@`")]
    HunkHeader(usize),
    /// The lines of a hunk do not add up to its counts.
    #[error("line {0}: the lines of the hunk do not add up to the counts of its header")]
    HunkCounts(usize),
    /// A line that the reader does not expect in the headers of a file.
    #[error("line {0}: unexpected line in the headers of a file")]
    Unexpected(usize),
}

/// The headers of a file that carry no content and change nothing that the scan reads.
const PLAIN_HEADERS: [&[u8]; 4] = [b"old mode ", b"new mode ", b"new file mode ", b"index "];

/// The headers of a rename or a copy.
const MOVE_HEADERS: [&[u8]; 6] = [
    b"similarity index ",
    b"dissimilarity index ",
    b"rename from ",
    b"rename to ",
    b"copy from ",
    b"copy to ",
];

/// Why a binary file is refused.
const BINARY_REASON: &str = "a binary file: its patch is compressed, so the secret scan cannot read \
                             it. Add text files only, or ask a maintainer to add this one";

/// The lines that a patch adds, in one text, with where each one comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddedLines {
    text: Vec<u8>,
    files: Vec<String>,
    runs: Vec<Run>,
    refused: Vec<RefusedFile>,
    count: u64,
    /// The number of the next line of `text`, from 1.
    next_line: u64,
}

/// Consecutive added lines of one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    /// The line of the text where the run starts.
    first: u64,
    /// How many lines the run has.
    len: u64,
    /// The index of the file in `files`.
    file: usize,
    /// The line of the file where the run starts.
    line: u64,
}

impl AddedLines {
    /// Reads the lines that `patch` adds.
    ///
    /// # Errors
    ///
    /// Returns a [`PatchError`] when the patch is not one that `git diff --binary --full-index
    /// --no-renames` writes.
    pub fn read(patch: &[u8]) -> Result<Self, PatchError> {
        let mut added = Self {
            next_line: 1,
            ..Self::default()
        };
        let Some(body) = patch.strip_suffix(b"\n") else {
            return if patch.is_empty() {
                Ok(added)
            } else {
                Err(PatchError::MissingNewline)
            };
        };
        let lines: Vec<&[u8]> = body.split(|byte| *byte == b'\n').collect();
        let mut index = 0;
        while index < lines.len() {
            index = added.read_file(&lines, index)?;
        }
        Ok(added)
    }

    /// The added lines, each ended with a newline, with an empty line before each run.
    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// How many lines the patch adds, in text files.
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// The binary files that the patch creates or changes, which the scan cannot read.
    pub fn refused(&self) -> &[RefusedFile] {
        &self.refused
    }

    /// The file and the line of line `line` of [`text`](Self::text), from 1. `None` for an empty
    /// line between two runs, or a line past the end.
    pub fn locate(&self, line: u64) -> Option<(&str, u64)> {
        let after = self.runs.partition_point(|run| run.first <= line);
        let run = self.runs.get(after.checked_sub(1)?)?;
        let offset = line - run.first;
        (offset < run.len).then(|| (self.files[run.file].as_str(), run.line + offset))
    }

    /// Reads the section of one file, from its `diff --git` line. Returns the index of the line
    /// after it.
    fn read_file(&mut self, lines: &[&[u8]], start: usize) -> Result<usize, PatchError> {
        let first = lines[start];
        let label = first
            .strip_prefix(b"diff --git ")
            .ok_or(PatchError::NotADiff(start + 1))?;
        let label = file_label(label).ok_or(PatchError::Paths(start + 1))?;
        let mut deleted = false;
        let mut index = start + 1;
        while let Some(line) = lines.get(index) {
            if line.starts_with(b"diff --git ") {
                break;
            }
            if line.starts_with(b"deleted file mode ") {
                deleted = true;
            } else if MOVE_HEADERS.iter().any(|header| line.starts_with(header)) {
                return Err(PatchError::Rename(index + 1));
            } else if line.starts_with(b"Binary files ") {
                return Err(PatchError::BinaryWithoutData(index + 1));
            } else if *line == b"GIT binary patch" {
                if !deleted {
                    self.refused.push(RefusedFile {
                        file: label,
                        reason: BINARY_REASON.to_owned(),
                    });
                }
                // Base85 lines hold no space, so no line of the binary blocks starts with
                // `diff --git `: the next file starts at the first one that does.
                let end = lines[index..]
                    .iter()
                    .position(|line| line.starts_with(b"diff --git "))
                    .map_or(lines.len(), |offset| index + offset);
                return Ok(end);
            } else if line.starts_with(b"--- ") {
                return self.read_text(lines, index, label);
            } else if !PLAIN_HEADERS.iter().any(|header| line.starts_with(header)) {
                return Err(PatchError::Unexpected(index + 1));
            }
            index += 1;
        }
        // No content: a change of mode, or an empty file created or deleted.
        Ok(index)
    }

    /// Reads the `---` and `+++` lines of a file and its hunks. Returns the index of the line
    /// after them.
    fn read_text(
        &mut self,
        lines: &[&[u8]],
        start: usize,
        label: String,
    ) -> Result<usize, PatchError> {
        if !lines
            .get(start + 1)
            .is_some_and(|line| line.starts_with(b"+++ "))
        {
            return Err(PatchError::MissingNewPath(start + 2));
        }
        let file = self.files.len();
        self.files.push(label);
        let mut index = start + 2;
        let mut hunks = 0_usize;
        while let Some(line) = lines.get(index) {
            if !line.starts_with(b"@@ ") {
                break;
            }
            let header = HunkHeader::parse(line).ok_or(PatchError::HunkHeader(index + 1))?;
            index = self.read_hunk(lines, index + 1, header, file)?;
            hunks += 1;
        }
        if hunks == 0 {
            return Err(PatchError::HunkHeader(index + 1));
        }
        if !self.runs.last().is_some_and(|run| run.file == file) {
            // The file adds no line: forget it.
            self.files.pop();
        }
        Ok(index)
    }

    /// Reads the lines of one hunk, by the counts of its header. Returns the index of the line
    /// after it.
    fn read_hunk(
        &mut self,
        lines: &[&[u8]],
        start: usize,
        header: HunkHeader,
        file: usize,
    ) -> Result<usize, PatchError> {
        let mut old = header.old_count;
        let mut new = header.new_count;
        let mut line_number = header.new_start;
        let mut index = start;
        while old > 0 || new > 0 {
            let counts = || PatchError::HunkCounts(index + 1);
            let line = lines.get(index).ok_or_else(counts)?;
            match line.first() {
                Some(b' ') => {
                    old = old.checked_sub(1).ok_or_else(counts)?;
                    new = new.checked_sub(1).ok_or_else(counts)?;
                    line_number += 1;
                }
                Some(b'-') => old = old.checked_sub(1).ok_or_else(counts)?,
                Some(b'+') => {
                    new = new.checked_sub(1).ok_or_else(counts)?;
                    self.add(file, line_number, &line[1..]);
                    line_number += 1;
                }
                // `\ No newline at end of file`, after the line it is about.
                Some(b'\\') => {}
                _ => return Err(counts()),
            }
            index += 1;
        }
        while lines.get(index).is_some_and(|line| line.starts_with(b"\\")) {
            index += 1;
        }
        Ok(index)
    }

    /// Adds one line of `file`, at `line` in the new file.
    fn add(&mut self, file: usize, line: u64, content: &[u8]) {
        match self.runs.last_mut() {
            Some(run) if run.file == file && run.line + run.len == line => run.len += 1,
            _ => {
                // An empty line before each run, so that no rule joins two runs.
                self.text.push(b'\n');
                self.next_line += 1;
                self.runs.push(Run {
                    first: self.next_line,
                    len: 1,
                    file,
                    line,
                });
            }
        }
        self.text.extend_from_slice(content);
        self.text.push(b'\n');
        self.next_line += 1;
        self.count += 1;
    }
}

/// The counts of a hunk header: `@@ -a,b +c,d @@`, where a missing count is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HunkHeader {
    old_count: u64,
    new_start: u64,
    new_count: u64,
}

impl HunkHeader {
    fn parse(line: &[u8]) -> Option<Self> {
        let rest = line.strip_prefix(b"@@ -")?;
        let (_old_start, old_count, rest) = range(rest)?;
        let rest = rest.strip_prefix(b" +")?;
        let (new_start, new_count, rest) = range(rest)?;
        let rest = rest.strip_prefix(b" @@")?;
        (rest.is_empty() || rest.starts_with(b" ")).then_some(Self {
            old_count,
            new_start,
            new_count,
        })
    }
}

/// A range of a hunk header, `start` or `start,count`, and the text after it.
fn range(text: &[u8]) -> Option<(u64, u64, &[u8])> {
    let (start, rest) = number(text)?;
    match rest.strip_prefix(b",") {
        Some(rest) => {
            let (count, rest) = number(rest)?;
            Some((start, count, rest))
        }
        None => Some((start, 1, rest)),
    }
}

/// A decimal number at the start of `text`, and the text after it.
fn number(text: &[u8]) -> Option<(u64, &[u8])> {
    let digits = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let (digits, rest) = text.split_at(digits);
    let value = core::str::from_utf8(digits).ok()?.parse().ok()?;
    Some((value, rest))
}

/// The file of a `diff --git` line, after its keyword, as Git writes it: `b/<path>`, or the path
/// quoted C-style. Without a rename or a copy both paths are the same, so the line splits in its
/// middle, even when the path holds spaces.
fn file_label(paths: &[u8]) -> Option<String> {
    if paths.len().is_multiple_of(2) {
        return None;
    }
    let middle = paths.len() / 2;
    let (old, rest) = paths.split_at(middle);
    let new = rest.strip_prefix(b" ")?;
    let (quote, old, new) = match (old.strip_prefix(b"\""), new.strip_prefix(b"\"")) {
        (Some(old), Some(new)) => ("\"", old, new),
        (None, None) => ("", old, new),
        _ => return None,
    };
    let old = old.strip_prefix(b"a/")?;
    let new = new.strip_prefix(b"b/")?;
    (old == new).then(|| format!("{quote}{}", String::from_utf8_lossy(new)))
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{AddedLines, PatchError, file_label};

    const BLOB: &str = "1111111111111111111111111111111111111111";
    const NEW_BLOB: &str = "2222222222222222222222222222222222222222";

    /// The section of a file that changes `path`, with `hunks`.
    fn changed(path: &str, hunks: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\nindex {BLOB}..{NEW_BLOB} 100644\n--- a/{path}\n\
             +++ b/{path}\n{hunks}"
        )
    }

    fn read(patch: &str) -> AddedLines {
        AddedLines::read(patch.as_bytes()).expect("should read the patch")
    }

    fn text(added: &AddedLines) -> String {
        String::from_utf8(added.text().to_vec()).expect("the text should be UTF-8")
    }

    #[test]
    fn an_empty_patch_adds_nothing() {
        let added = read("");

        assert_eq!(added.count(), 0);
        assert!(added.text().is_empty(), "should hold no text");
    }

    #[test]
    fn keeps_only_the_added_lines_with_their_line_numbers() {
        let patch = changed(
            "src/lib.rs",
            "@@ -1,4 +1,5 @@\n context one\n-removed\n+added two\n+added three\n context four\n \
             context five\n",
        );

        let added = read(&patch);

        assert_eq!(text(&added), "\nadded two\nadded three\n");
        assert_eq!(added.count(), 2);
        assert_eq!(added.locate(1), None, "the empty line before a run");
        assert_eq!(added.locate(2), Some(("src/lib.rs", 2)));
        assert_eq!(added.locate(3), Some(("src/lib.rs", 3)));
        assert_eq!(added.locate(4), None, "past the end");
        assert_eq!(added.locate(0), None, "before the start");
    }

    #[test]
    fn separates_distant_hunks_and_files_with_an_empty_line() {
        let patch = format!(
            "{}{}",
            changed(
                "a.txt",
                "@@ -1 +1,2 @@\n one\n+two\n@@ -9 +10,2 @@\n nine\n+eleven\n"
            ),
            "diff --git a/b.txt b/b.txt\nnew file mode 100644\nindex \
             0000000000000000000000000000000000000000..3333333333333333333333333333333333333333\n\
             --- /dev/null\n+++ b/b.txt\n@@ -0,0 +1 @@\n+first\n",
        );

        let added = read(&patch);

        assert_eq!(text(&added), "\ntwo\n\neleven\n\nfirst\n");
        assert_eq!(added.locate(2), Some(("a.txt", 2)));
        assert_eq!(added.locate(4), Some(("a.txt", 11)));
        assert_eq!(added.locate(6), Some(("b.txt", 1)));
    }

    #[test]
    fn content_that_looks_like_a_header_stays_content() {
        let patch = changed(
            "notes.txt",
            "@@ -0,0 +1,3 @@\n+diff --git a/x b/x\n+@@ -1 +1 @@\n+--- a/x\n",
        );

        let added = read(&patch);

        assert_eq!(added.count(), 3);
        assert_eq!(text(&added), "\ndiff --git a/x b/x\n@@ -1 +1 @@\n--- a/x\n");
    }

    #[test]
    fn a_deleted_file_and_removed_lines_add_nothing() {
        let patch = format!(
            "diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\nindex {NEW_BLOB}..{}\n\
             --- a/gone.txt\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-one\n-two\n",
            "0".repeat(40)
        );

        let added = read(&patch);

        assert_eq!(added.count(), 0);
        assert!(added.text().is_empty(), "should hold no text");
    }

    #[test]
    fn reads_a_last_line_without_a_newline() {
        let patch = changed(
            "a.txt",
            "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of \
             file\n",
        );

        let added = read(&patch);

        assert_eq!(text(&added), "\nnew\n");
        assert_eq!(added.locate(2), Some(("a.txt", 1)));
    }

    #[test]
    fn a_change_of_mode_carries_no_content() {
        let patch = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";

        let added = read(patch);

        assert_eq!(added.count(), 0);
        assert!(added.refused().is_empty(), "should refuse nothing");
    }

    #[test]
    fn refuses_a_new_or_changed_binary_file_but_not_a_deleted_one() {
        let patch = format!(
            "diff --git a/logo.bin b/logo.bin\nnew file mode 100644\nindex {}..{NEW_BLOB}\nGIT \
             binary patch\nliteral 3\nKcmZQzWB>pF00961\n\nliteral 0\nHcmV?d00001\n\n\
             diff --git a/old.bin b/old.bin\ndeleted file mode 100644\nindex {BLOB}..{}\nGIT \
             binary patch\nliteral 0\nHcmV?d00001\n\nliteral 3\nKcmZQzWB>pF00961\n\n",
            "0".repeat(40),
            "0".repeat(40)
        );

        let added = read(&patch);

        let refused: Vec<&str> = added
            .refused()
            .iter()
            .map(|file| file.file.as_str())
            .collect();
        assert_eq!(refused, vec!["logo.bin"]);
        assert!(
            added.refused()[0].reason.contains("binary"),
            "should say why: {:?}",
            added.refused()
        );
    }

    #[test]
    fn names_a_quoted_path_as_git_quotes_it() {
        let patch = "diff --git \"a/caf\\303\\251 x.txt\" \"b/caf\\303\\251 x.txt\"\nnew file \
                     mode 100644\nindex 0000000000000000000000000000000000000000..\
                     3333333333333333333333333333333333333333\n--- /dev/null\n+++ \
                     \"b/caf\\303\\251 x.txt\"\n@@ -0,0 +1 @@\n+hello\n";

        let added = read(patch);

        assert_eq!(added.locate(2), Some(("\"caf\\303\\251 x.txt\"", 1)));
    }

    #[test]
    fn splits_paths_with_spaces_in_the_middle() {
        assert_eq!(
            file_label(b"a/my file.txt b/my file.txt"),
            Some("my file.txt".to_owned())
        );
        assert_eq!(file_label(b"a/x b/y"), None);
        assert_eq!(file_label(b"a/x  b/x"), None);
        assert_eq!(file_label(b"x/a y/a"), None);
    }

    #[test]
    fn fails_closed_on_what_git_diff_never_writes() {
        let cases: Vec<(String, PatchError)> = vec![
            (
                "diff --git a/x b/x\n".to_owned() + "no newline",
                PatchError::MissingNewline,
            ),
            ("garbage\n".to_owned(), PatchError::NotADiff(1)),
            ("diff --git a/x b/y\n".to_owned(), PatchError::Paths(1)),
            (
                "diff --git a/x b/x\nsimilarity index 90%\n".to_owned(),
                PatchError::Rename(2),
            ),
            (
                "diff --git a/x b/x\nBinary files a/x and b/x differ\n".to_owned(),
                PatchError::BinaryWithoutData(2),
            ),
            (
                "diff --git a/x b/x\n--- a/x\nnot plus\n".to_owned(),
                PatchError::MissingNewPath(3),
            ),
            (
                "diff --git a/x b/x\n--- a/x\n+++ b/x\n".to_owned(),
                PatchError::HunkHeader(4),
            ),
            (changed("x", "@@ -1 +1 @@x\n"), PatchError::HunkHeader(5)),
            (
                changed("x", "@@ -1,2 +1,2 @@\n a\n"),
                PatchError::HunkCounts(7),
            ),
            (
                changed("x", "@@ -1 +1 @@\n a\n+b\n"),
                PatchError::NotADiff(7),
            ),
            (changed("x", "@@ -0,0 +1 @@\n\n"), PatchError::HunkCounts(6)),
            (
                "diff --git a/x b/x\nsomething else\n".to_owned(),
                PatchError::Unexpected(2),
            ),
        ];

        for (patch, expected) in cases {
            let result = AddedLines::read(patch.as_bytes());

            assert_eq!(result, Err(expected), "patch {patch:?}");
        }
    }
}
