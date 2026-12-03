// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The allowlist and the table of section 7, "Command Allowlist", hold the same rules in the same
//! order, and each row that denies an argument or asks for review cites its source.

use krixis_policy::COMMAND_ALLOWLIST;
use similar_asserts::assert_eq;

const SPECIFICATION: &str = include_str!("../../../../docs/specification.md");

/// A rule as the table writes it: the program, the subcommand, the denied arguments and the
/// review.
type Rule = (&'static str, Option<&'static str>, Vec<&'static str>, bool);

/// One row of the table of "Command Allowlist".
struct Row {
    programs: Vec<&'static str>,
    subcommands: Vec<&'static str>,
    denied: Vec<&'static str>,
    review: bool,
    why: &'static str,
}

/// The words between backticks in `cell`.
fn quoted(cell: &'static str) -> Vec<&'static str> {
    cell.split('`').skip(1).step_by(2).collect()
}

/// The rows of the table of "Command Allowlist".
fn rows() -> Vec<Row> {
    let section = SPECIFICATION
        .split_once("\n### Command Allowlist\n")
        .expect("the specification should have a section \"Command Allowlist\"")
        .1;
    let section = section
        .split_once("\n### ")
        .map_or(section, |(section, _)| section);
    section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.split('|').collect();
            assert_eq!(cells.len(), 7, "the row {line:?} should have five columns");
            let review = match cells[4].trim() {
                "Yes" => true,
                "No" => false,
                other => panic!("the review of {line:?} should be Yes or No, not {other:?}"),
            };
            Row {
                programs: quoted(cells[1]),
                subcommands: quoted(cells[2]),
                denied: quoted(cells[3]),
                review,
                why: cells[5],
            }
        })
        .collect()
}

#[test]
fn the_table_holds_the_allowlist() {
    let table: Vec<Rule> = rows()
        .into_iter()
        .flat_map(|row| {
            let subcommands: Vec<Option<&str>> = if row.subcommands.is_empty() {
                vec![None]
            } else {
                row.subcommands.iter().copied().map(Some).collect()
            };
            row.programs
                .iter()
                .flat_map(|program| {
                    subcommands
                        .iter()
                        .map(|subcommand| (*program, *subcommand, row.denied.clone(), row.review))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let allowlist: Vec<Rule> = COMMAND_ALLOWLIST
        .iter()
        .map(|rule| {
            (
                rule.program,
                rule.subcommand,
                rule.denied.to_vec(),
                rule.review,
            )
        })
        .collect();
    assert_eq!(table, allowlist);
}

#[test]
fn each_row_that_denies_or_reviews_cites_its_source() {
    for row in rows() {
        if !row.denied.is_empty() || row.review {
            assert!(
                row.why.contains("(["),
                "the row of {:?} should cite a source",
                row.programs
            );
        }
    }
}
