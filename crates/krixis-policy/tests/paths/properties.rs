// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Property tests of the normalization, the matching and the forbidden paths.
//!
//! The matching is checked against a naive matcher that follows the glob syntax word for word, on
//! short patterns and paths, where its exponential time does not matter.

use krixis_policy::{
    BUILT_IN_FORBIDDEN_PATHS, Case, Denial, ForbiddenPaths, PathError, PathVerdict, Pattern,
    RepoPath,
};
use proptest::prelude::{BoxedStrategy, Just, Strategy};
use proptest::sample::Index;
use proptest::{collection, prop_assert, prop_assert_eq, prop_oneof, proptest};

use super::harness::{lift, path};

/// A name: one segment of a normalized path.
fn name() -> BoxedStrategy<String> {
    "[a-zA-Z0-9_.-]{1,8}"
        .prop_filter("a name is not `.` or `..`", |name| {
            name != "." && name != ".."
        })
        .boxed()
}

/// The segments of a normalized path.
fn names() -> BoxedStrategy<Vec<String>> {
    collection::vec(name(), 1..6).boxed()
}

/// A segment of a raw path: a name, `.`, `..` or empty.
fn raw_segment() -> BoxedStrategy<String> {
    prop_oneof![
        4 => name(),
        1 => Just(".".to_owned()),
        1 => Just("..".to_owned()),
        1 => Just(String::new()),
    ]
    .boxed()
}

/// The naive matcher of one segment: `*` tries every run, `?` one character.
fn naive_name(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|taken| naive_name(rest, &name[taken..])),
        Some(('?', rest)) => !name.is_empty() && naive_name(rest, &name[1..]),
        Some((literal, rest)) => name.first() == Some(literal) && naive_name(rest, &name[1..]),
    }
}

/// The naive matcher of a path: `**` tries every number of segments.
fn naive(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|taken| naive(rest, &path[taken..])),
        Some((segment, rest)) => path.split_first().is_some_and(|(name, after)| {
            let segment: Vec<char> = segment.chars().collect();
            let name: Vec<char> = name.chars().collect();
            naive_name(&segment, &name) && naive(rest, after)
        }),
    }
}

/// A short segment of a pattern over a small alphabet, so that matches are frequent: `**`, or
/// `a`, `B`, `*` and `?` with no `**` inside.
fn pattern_segment() -> BoxedStrategy<String> {
    prop_oneof![
        1 => Just("**".to_owned()),
        4 => "[aB*?]{1,4}".prop_filter("`**` is a whole segment", |segment| {
            !segment.contains("**")
        }),
    ]
    .boxed()
}

/// A short path over the alphabet `a`, `A`, `b` and `B`.
fn short_path() -> BoxedStrategy<Vec<String>> {
    collection::vec("[aAbB]{1,4}", 1..5).boxed()
}

proptest! {
    #[test]
    fn a_normalized_path_normalizes_to_itself(names in names()) {
        let joined = names.join("/");
        let normalized = RepoPath::new(&joined).expect("a path of names should normalize");
        prop_assert_eq!(normalized.as_str(), joined.as_str());
        prop_assert_eq!(RepoPath::new(normalized.as_str()), Ok(normalized.clone()));
    }

    #[test]
    fn dot_segments_and_inner_dot_dot_change_nothing(
        names in names(),
        detours in collection::vec((proptest::bool::ANY, name()), 1..6),
    ) {
        // Before each name, maybe a `.` segment, or a name and a `..` that goes back.
        let mut raw = Vec::new();
        for (name, (dot, detour)) in names.iter().zip(detours.iter().cycle()) {
            if *dot {
                raw.push(".".to_owned());
            } else {
                raw.push(detour.clone());
                raw.push("..".to_owned());
            }
            raw.push(name.clone());
        }
        let normalized = RepoPath::new(&raw.join("/")).expect("the path should normalize");
        prop_assert_eq!(normalized.as_str(), names.join("/"));
    }

    #[test]
    fn normalization_holds_its_invariants(segments in collection::vec(raw_segment(), 1..8)) {
        let raw = segments.join("/");
        if let Ok(normalized) = RepoPath::new(&raw) {
            prop_assert!(!normalized.as_str().starts_with('/'));
            for segment in normalized.segments() {
                prop_assert!(!segment.is_empty() && segment != "." && segment != "..");
            }
            prop_assert_eq!(RepoPath::new(normalized.as_str()), Ok(normalized.clone()));
        }
    }

    #[test]
    fn an_absolute_path_is_rejected(names in names()) {
        let raw = format!("/{}", names.join("/"));
        prop_assert_eq!(RepoPath::new(&raw), Err(PathError::Absolute { path: raw.clone() }));
    }

    #[test]
    fn a_dot_dot_above_the_root_is_rejected(names in names(), extra in 1..3_usize) {
        let mut raw: Vec<String> = names.clone();
        raw.extend(core::iter::repeat_n("..".to_owned(), names.len() + extra));
        let raw = raw.join("/");
        prop_assert_eq!(RepoPath::new(&raw), Err(PathError::Escape { path: raw.clone() }));
    }

    #[test]
    fn matching_agrees_with_the_naive_matcher(
        pattern in collection::vec(pattern_segment(), 1..5),
        path in short_path(),
    ) {
        let parsed = Pattern::new(&pattern.join("/")).expect("the pattern should parse");
        let normalized = RepoPath::new(&path.join("/")).expect("the path should normalize");
        let segments: Vec<&str> = pattern.iter().map(String::as_str).collect();
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        prop_assert_eq!(
            parsed.matches(&normalized, Case::Sensitive),
            naive(&segments, &names),
        );
        let lower_pattern: Vec<String> = pattern.iter().map(|s| s.to_lowercase()).collect();
        let lower_path: Vec<String> = path.iter().map(|s| s.to_lowercase()).collect();
        let lower_segments: Vec<&str> = lower_pattern.iter().map(String::as_str).collect();
        let lower_names: Vec<&str> = lower_path.iter().map(String::as_str).collect();
        prop_assert_eq!(
            parsed.matches(&normalized, Case::Insensitive),
            naive(&lower_segments, &lower_names),
        );
    }

    #[test]
    fn a_path_matches_itself_as_a_pattern(names in names()) {
        let joined = names.join("/");
        let normalized = path(&joined);
        let literal = Pattern::new(&joined).expect("a path should parse as a pattern");
        prop_assert!(literal.matches(&normalized, Case::Sensitive));
    }

    #[test]
    fn wildcards_widen_a_literal_pattern(names in names(), at in proptest::arbitrary::any::<Index>()) {
        let normalized = path(&names.join("/"));
        let chosen = at.index(names.len());

        // The chosen segment as `*`.
        let mut starred = names.clone();
        "*".clone_into(&mut starred[chosen]);
        // One character of the chosen segment as `?`.
        let mut questioned = names.clone();
        let mut characters: Vec<char> = questioned[chosen].chars().collect();
        let character = at.index(characters.len());
        characters[character] = '?';
        questioned[chosen] = characters.into_iter().collect();
        // `**` for the chosen segment and the ones after it, then for the ones before it.
        let mut under = names[..chosen].to_vec();
        under.push("**".to_owned());
        let mut above = vec!["**".to_owned()];
        above.extend_from_slice(&names[chosen..]);

        for widened in [starred, questioned, under, above] {
            let widened = Pattern::new(&widened.join("/")).expect("the pattern should parse");
            prop_assert!(
                widened.matches(&normalized, Case::Sensitive),
                "pattern {} should match path {}",
                widened,
                normalized,
            );
        }
    }

    #[test]
    fn a_sensitive_match_is_an_insensitive_match(
        pattern in collection::vec(pattern_segment(), 1..5),
        path in short_path(),
    ) {
        let parsed = Pattern::new(&pattern.join("/")).expect("the pattern should parse");
        let normalized = RepoPath::new(&path.join("/")).expect("the path should normalize");
        if parsed.matches(&normalized, Case::Sensitive) {
            prop_assert!(parsed.matches(&normalized, Case::Insensitive));
        }
    }

    #[test]
    fn a_built_in_file_is_denied_at_any_depth(
        directories in collection::vec(name(), 0..4),
        entry in proptest::arbitrary::any::<Index>(),
        intent in collection::vec(pattern_segment(), 0..3),
    ) {
        // The entries that start with `**/` name a file at any depth.
        let nested: Vec<&str> = BUILT_IN_FORBIDDEN_PATHS
            .iter()
            .filter_map(|entry| entry.strip_prefix("**/"))
            .collect();
        let file = nested[entry.index(nested.len())];
        let mut segments = directories.clone();
        segments.push(file.to_owned());
        let forbidden = ForbiddenPaths::new(&intent, []);
        prop_assert!(forbidden.check(&path(&segments.join("/"))).is_denied());
    }

    #[test]
    fn an_intent_pattern_wins_over_every_override(
        directories in collection::vec(name(), 0..3),
        with_override in proptest::bool::ANY,
    ) {
        let mut segments = directories.clone();
        segments.push("Cargo.lock".to_owned());
        let value = segments.join("/");
        let overrides = if with_override {
            vec![lift("**/Cargo.lock", &value)]
        } else {
            Vec::new()
        };
        let forbidden = ForbiddenPaths::new(["**/Cargo.lock"], overrides);
        prop_assert!(forbidden.errors().is_empty());
        prop_assert!(matches!(
            forbidden.check(&path(&value)),
            PathVerdict::Denied(Denial::Intent(_) | Denial::BuiltIn(_))
        ));
    }

    #[test]
    fn adding_an_intent_pattern_never_allows_a_path(
        intent in collection::vec(collection::vec(pattern_segment(), 1..4), 0..4),
        extra in collection::vec(pattern_segment(), 1..4),
        path_names in short_path(),
    ) {
        let intent: Vec<String> = intent.iter().map(|segments| segments.join("/")).collect();
        let normalized = path(&path_names.join("/"));
        let before = ForbiddenPaths::new(&intent, []);
        let mut wider = intent.clone();
        wider.push(extra.join("/"));
        let after = ForbiddenPaths::new(&wider, []);
        if before.check(&normalized).is_denied() {
            prop_assert!(after.check(&normalized).is_denied());
        }
    }

    #[test]
    fn an_invalid_pattern_anywhere_denies_every_path(
        intent in collection::vec(collection::vec(pattern_segment(), 1..4), 0..4),
        invalid in prop_oneof![
            Just(""),
            Just("/a"),
            Just("a//b"),
            Just("a/"),
            Just("./a"),
            Just("a/../b"),
            Just("a**"),
        ],
        at in proptest::arbitrary::any::<Index>(),
        names in names(),
    ) {
        let mut intent: Vec<String> = intent.iter().map(|segments| segments.join("/")).collect();
        intent.insert(at.index(intent.len() + 1), invalid.to_owned());
        let forbidden = ForbiddenPaths::new(&intent, []);
        prop_assert_eq!(forbidden.errors().len(), 1);
        prop_assert!(matches!(
            forbidden.check(&path(&names.join("/"))),
            PathVerdict::Denied(Denial::InvalidPolicy(_))
        ));
    }
}

#[test]
fn stars_do_not_backtrack_exponentially() {
    // A naive matcher tries every split of the 300 characters among 40 stars, and never ends.
    let segment = format!("{}b", "*a".repeat(40));
    let pattern = Pattern::new(&segment).expect("the pattern should parse");
    let long = path(&"a".repeat(300));
    assert!(!pattern.matches(&long, Case::Insensitive));
}

#[test]
fn double_stars_do_not_backtrack_exponentially() {
    // A naive matcher tries every split of the 80 segments among 40 `**`.
    let pattern =
        Pattern::new(&format!("{}b", "**/a/".repeat(40))).expect("the pattern should parse");
    let deep = path(&vec!["a"; 80].join("/"));
    assert!(!pattern.matches(&deep, Case::Insensitive));
}
