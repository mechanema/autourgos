// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The built-in list and the table of section 7, "Forbidden Paths", hold the same patterns in the
//! same order, and each row of the table cites its source.

use krixis_policy::BUILT_IN_FORBIDDEN_PATHS;
use similar_asserts::assert_eq;

const SPECIFICATION: &str = include_str!("../../../../docs/specification.md");

/// The rows of the table of "Forbidden Paths": the patterns of the first column, and the second
/// column.
fn rows() -> Vec<(Vec<&'static str>, &'static str)> {
    let section = SPECIFICATION
        .split_once("\n### Forbidden Paths\n")
        .expect("the specification should have a section \"Forbidden Paths\"")
        .1;
    let section = section
        .split_once("\n### ")
        .map_or(section, |(section, _)| section);
    section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.split('|').collect();
            let patterns = cells[1].split('`').skip(1).step_by(2).collect();
            (patterns, cells[2])
        })
        .collect()
}

#[test]
fn the_table_holds_the_built_in_list() {
    let patterns: Vec<&str> = rows()
        .into_iter()
        .flat_map(|(patterns, _)| patterns)
        .collect();
    assert_eq!(patterns, BUILT_IN_FORBIDDEN_PATHS);
}

#[test]
fn each_row_cites_its_source() {
    for (patterns, why) in rows() {
        assert!(
            why.contains("(["),
            "the row of {patterns:?} should cite a source"
        );
    }
}
