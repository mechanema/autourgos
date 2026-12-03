// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The glob syntax of section 7 of the specification, "Forbidden Paths".

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::path::RepoPath;

/// A pattern that breaks the glob syntax.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PatternError {
    /// The pattern is empty.
    #[error("the pattern is empty")]
    Empty,
    /// The pattern starts with `/`.
    #[error("pattern {pattern:?} starts with `/`")]
    Absolute {
        /// The pattern as given.
        pattern: String,
    },
    /// The pattern has an empty segment: two `/` in a row, or a `/` at the end.
    #[error("pattern {pattern:?} has an empty segment")]
    EmptySegment {
        /// The pattern as given.
        pattern: String,
    },
    /// The pattern has a `.` or `..` segment. A normalized path has none, so the pattern would
    /// match no path.
    #[error("pattern {pattern:?} has a `.` or `..` segment")]
    DotSegment {
        /// The pattern as given.
        pattern: String,
    },
    /// A segment holds `**` and other characters. `**` is a whole segment.
    #[error("pattern {pattern:?} has `**` inside a segment, not as a whole segment")]
    DoubleStar {
        /// The pattern as given.
        pattern: String,
    },
}

/// Whether matching tells upper case from lower case.
///
/// Matching takes it as an argument, so that each list chooses: the forbidden lists fold case to
/// fail closed, and a list of allowed paths can match exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Case {
    /// A character matches only itself.
    Sensitive,
    /// A character matches another one when both have the same lowercase mapping, as
    /// [`char::to_lowercase`] gives it: `M` matches `m`.
    Insensitive,
}

impl Case {
    fn eq(self, pattern: char, path: char) -> bool {
        match self {
            Self::Sensitive => pattern == path,
            Self::Insensitive => pattern == path || pattern.to_lowercase().eq(path.to_lowercase()),
        }
    }
}

/// One element of a segment of a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    /// A character that matches itself.
    Literal(char),
    /// `?`: one character.
    AnyChar,
    /// `*`: any run of characters, the empty one included.
    AnyRun,
}

/// One segment of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    /// `**`: zero or more whole segments.
    AnyDepth,
    /// One segment of the path.
    Name(Vec<Token>),
}

/// A glob pattern of the specification, parsed.
///
/// - A pattern is a path relative to the repository root, with `/` as separator. It never starts
///   with `/`, and has no empty, `.` or `..` segment.
/// - `*` matches any run of characters inside one segment, the empty run included. It never
///   matches `/`.
/// - `**` is a whole segment. It matches zero or more segments: `a/**` matches `a` and every path
///   under `a/`, and `**/x` matches `x` at any depth, the root included.
/// - `?` matches one character other than `/`.
/// - Every other character matches itself. There is no escape and no character class: `[` and `\`
///   match themselves.
///
/// A pattern matches a whole [`RepoPath`], from the root to the last segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    source: String,
    segments: Vec<Segment>,
}

impl Pattern {
    /// Parses `pattern`.
    ///
    /// # Errors
    ///
    /// Returns [`PatternError`] when `pattern` is empty, starts with `/`, has an empty, `.` or
    /// `..` segment, or holds `**` inside a segment with other characters.
    pub fn new(pattern: &str) -> Result<Self, PatternError> {
        let invalid = |error: fn(String) -> PatternError| error(pattern.into());
        if pattern.is_empty() {
            return Err(PatternError::Empty);
        }
        if pattern.starts_with('/') {
            return Err(invalid(|pattern| PatternError::Absolute { pattern }));
        }
        let segments = pattern
            .split('/')
            .map(|segment| match segment {
                "" => Err(invalid(|pattern| PatternError::EmptySegment { pattern })),
                "." | ".." => Err(invalid(|pattern| PatternError::DotSegment { pattern })),
                "**" => Ok(Segment::AnyDepth),
                name if name.contains("**") => {
                    Err(invalid(|pattern| PatternError::DoubleStar { pattern }))
                }
                name => Ok(Segment::Name(
                    name.chars()
                        .map(|character| match character {
                            '*' => Token::AnyRun,
                            '?' => Token::AnyChar,
                            other => Token::Literal(other),
                        })
                        .collect(),
                )),
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            source: pattern.into(),
            segments,
        })
    }

    /// The pattern as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Whether the pattern matches the whole of `path`, with `case`.
    ///
    /// The match runs in `O(p × s)` time, for a pattern of `p` characters and a path of `s`
    /// characters. It fills a table over the segments of the pattern and of the path, so `**`
    /// never backtracks, and inside a segment `*` restarts the match at most once per character.
    /// A pattern from issue text cannot make it run for long.
    #[must_use]
    pub fn matches(&self, path: &RepoPath, case: Case) -> bool {
        let names: Vec<&str> = path.segments().collect();
        // `rest[j]`: whether the segments of the pattern after the current one match the segments
        // of the path from `j`. After the last segment of the pattern, only the end of the path
        // matches.
        let mut rest = vec![false; names.len() + 1];
        rest[names.len()] = true;
        for segment in self.segments.iter().rev() {
            let mut here = vec![false; names.len() + 1];
            match segment {
                Segment::AnyDepth => {
                    // `**` matches no segment, or one segment and then `**` again.
                    here[names.len()] = rest[names.len()];
                    for at in (0..names.len()).rev() {
                        here[at] = rest[at] || here[at + 1];
                    }
                }
                Segment::Name(tokens) => {
                    for (at, name) in names.iter().enumerate() {
                        here[at] = rest[at + 1] && name_matches(tokens, name, case);
                    }
                }
            }
            rest = here;
        }
        rest[0]
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.source)
    }
}

/// Whether `tokens` match the whole of `name`, one segment of a path.
///
/// On a mismatch, the last `*` takes one more character and the match goes on from there. A later
/// `*` can take any run that an earlier one could, so only the last one ever needs to grow: each
/// character of `name` restarts the match at most once, and no input runs in exponential time.
fn name_matches(tokens: &[Token], name: &str, case: Case) -> bool {
    let mut token = 0;
    let mut at = 0;
    // The token after the last `*`, and where its run of characters ends in `name`.
    let mut star: Option<(usize, usize)> = None;
    loop {
        let character = name[at..].chars().next();
        match (tokens.get(token), character) {
            (Some(Token::AnyRun), _) => {
                token += 1;
                star = Some((token, at));
                continue;
            }
            (Some(Token::AnyChar), Some(character)) => {
                token += 1;
                at += character.len_utf8();
                continue;
            }
            (Some(Token::Literal(literal)), Some(character)) if case.eq(*literal, character) => {
                token += 1;
                at += character.len_utf8();
                continue;
            }
            (None, None) => return true,
            _ => {}
        }
        let Some((after, end)) = star else {
            return false;
        };
        let Some(taken) = name[end..].chars().next() else {
            return false;
        };
        star = Some((after, end + taken.len_utf8()));
        token = after;
        at = end + taken.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use super::{Case, Pattern, PatternError, Token, name_matches};
    use crate::path::RepoPath;

    fn matches(pattern: &str, path: &str, case: Case) -> bool {
        Pattern::new(pattern)
            .expect("the pattern should parse")
            .matches(
                &RepoPath::new(path).expect("the path should normalize"),
                case,
            )
    }

    #[test]
    fn star_stays_inside_a_segment() {
        assert!(matches("src/*.rs", "src/lib.rs", Case::Sensitive));
        assert!(!matches("src/*.rs", "src/a/lib.rs", Case::Sensitive));
        assert!(matches("*", ".hidden", Case::Sensitive));
    }

    #[test]
    fn double_star_matches_zero_or_more_segments() {
        assert!(matches("a/**", "a", Case::Sensitive));
        assert!(matches("a/**", "a/b/c", Case::Sensitive));
        assert!(matches("**/x", "x", Case::Sensitive));
        assert!(matches("a/**/b", "a/b", Case::Sensitive));
        assert!(matches("a/**/b", "a/x/y/b", Case::Sensitive));
        assert!(!matches("a/**", "ab", Case::Sensitive));
    }

    #[test]
    fn question_mark_matches_one_character() {
        assert!(matches("?.rs", "é.rs", Case::Sensitive));
        assert!(!matches("?.rs", ".rs", Case::Sensitive));
    }

    #[test]
    fn case_is_an_argument() {
        assert!(!matches("Makefile", "MAKEFILE", Case::Sensitive));
        assert!(matches("Makefile", "MAKEFILE", Case::Insensitive));
    }

    #[test]
    fn the_last_star_grows_after_a_mismatch() {
        let tokens = [
            Token::AnyRun,
            Token::Literal('a'),
            Token::AnyRun,
            Token::Literal('b'),
        ];
        assert!(name_matches(&tokens, "xaxab", Case::Sensitive));
        assert!(!name_matches(&tokens, "xaxa", Case::Sensitive));
    }

    #[test]
    fn rejects_double_star_inside_a_segment() {
        assert_eq!(
            Pattern::new("a/**.rs"),
            Err(PatternError::DoubleStar {
                pattern: "a/**.rs".into()
            })
        );
    }
}
