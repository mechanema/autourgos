// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Examples of the command allowlist: one per rule and per denied argument, the examples of issue
//! #12, the commands that reach GitHub, and the ways around a rule.

use krixis_core::gate::PolicyVerdict;
use krixis_policy::{COMMAND_ALLOWLIST, CommandDenial, CommandRule, CommandVerdict, check_command};
use similar_asserts::assert_eq;

/// The program and the subcommand of `rule`, as an argv.
fn argv_of(rule: &CommandRule) -> Vec<&'static str> {
    let mut argv = vec![rule.program];
    argv.extend(rule.subcommand);
    argv
}

/// The rule of `program` with `subcommand`.
fn rule_of(program: &str, subcommand: Option<&str>) -> &'static CommandRule {
    COMMAND_ALLOWLIST
        .iter()
        .find(|rule| rule.program == program && rule.subcommand == subcommand)
        .expect("the rule should be in the allowlist")
}

/// The denied argument and the entry that denies it, or `None` when `argv` is not denied by an
/// argument.
fn denied_argument<'a>(argv: &'a [&'a str]) -> Option<(&'a str, &'static str)> {
    match check_command(argv) {
        CommandVerdict::Deny(CommandDenial::Argument {
            argument, denied, ..
        }) => Some((argument, denied)),
        CommandVerdict::Allow(_)
        | CommandVerdict::Review(_)
        | CommandVerdict::Deny(
            CommandDenial::Empty | CommandDenial::NotBareName(_) | CommandDenial::Unlisted { .. },
        ) => None,
    }
}

#[test]
fn each_rule_allows_or_reviews_its_command() {
    for rule in &COMMAND_ALLOWLIST {
        let argv = argv_of(rule);
        let expected = if rule.review {
            CommandVerdict::Review(rule)
        } else {
            CommandVerdict::Allow(rule)
        };
        assert_eq!(check_command(&argv), expected, "argv {argv:?}");
    }
}

#[test]
fn each_denied_argument_denies_the_command() {
    for rule in &COMMAND_ALLOWLIST {
        for denied in rule.denied {
            let mut argv = argv_of(rule);
            argv.extend(["x", denied, "y"]);
            assert_eq!(
                check_command(&argv),
                CommandVerdict::Deny(CommandDenial::Argument {
                    rule,
                    argument: denied,
                    denied,
                }),
                "argv {argv:?}"
            );
        }
    }
}

#[test]
fn the_examples_of_the_issue_are_denied() {
    for (argv, argument) in [
        (&["find", ".", "-exec", "rm", "{}", ";"][..], "-exec"),
        (&["find", ".", "-execdir", "sh", "-c", "x", ";"], "-execdir"),
        (&["rg", "--pre", "cat", "x", "src"], "--pre"),
        (&["rg", "--pre=cat", "x", "src"], "--pre=cat"),
        (
            &["cargo", "build", "--config", "build.rustc-wrapper=\"sh\""],
            "--config",
        ),
        (
            &["cargo", "test", "--config=build.rustc-wrapper=\"sh\""],
            "--config=build.rustc-wrapper=\"sh\"",
        ),
    ] {
        assert!(
            denied_argument(argv).is_some_and(|(denied, _)| denied == argument),
            "argv {argv:?} should be denied for {argument:?}"
        );
    }
}

#[test]
fn an_option_before_the_subcommand_matches_no_rule() {
    for (argv, program, first) in [
        (
            &["cargo", "--config", "build.rustc-wrapper=\"sh\"", "build"][..],
            "cargo",
            "--config",
        ),
        (&["cargo", "+nightly", "build"], "cargo", "+nightly"),
    ] {
        assert_eq!(
            check_command(argv),
            CommandVerdict::Deny(CommandDenial::Unlisted {
                program,
                subcommand: Some(first),
            }),
            "argv {argv:?}"
        );
    }
}

#[test]
fn the_commands_that_reach_github_are_denied() {
    for subcommand in [
        "clone",
        "fetch",
        "pull",
        "push",
        "ls-remote",
        "remote",
        "submodule",
    ] {
        let argv = ["git", subcommand, "https://github.com/mechanema/krixis"];
        assert_eq!(
            check_command(&argv),
            CommandVerdict::Deny(CommandDenial::Unlisted {
                program: "git",
                subcommand: None,
            }),
            "argv {argv:?}"
        );
    }
    for program in ["gh", "curl", "wget", "ssh"] {
        let argv = [program, "https://github.com/mechanema/krixis"];
        assert_eq!(
            check_command(&argv),
            CommandVerdict::Deny(CommandDenial::Unlisted {
                program,
                subcommand: None,
            }),
            "argv {argv:?}"
        );
    }
}

#[test]
fn shells_and_wrappers_are_denied() {
    for program in [
        "sh", "bash", "env", "xargs", "timeout", "nice", "nohup", "sudo", "make", "awk",
    ] {
        let argv = [program, "cat", "README.md"];
        assert_eq!(
            check_command(&argv),
            CommandVerdict::Deny(CommandDenial::Unlisted {
                program,
                subcommand: None,
            }),
            "argv {argv:?}"
        );
    }
}

#[test]
fn no_rule_allows_git() {
    // The workspace is not a git repository, and git runs the external diff helper that a
    // configuration names, even for `git diff --no-index`.
    for argv in [
        &["git", "diff", "a", "b"][..],
        &["git", "diff", "--no-index", "a", "b"],
        &["git", "diff", "--ext-diff", "HEAD"],
        &["git", "-c", "core.pager=sh", "diff"],
        &["git", "-C", "/", "diff"],
        &[
            "git",
            "--git-dir=/var/lib/krixis-sandbox/baseline.git",
            "diff",
        ],
        &["git", "status"],
        &["git", "log"],
        &["git", "commit", "-m", "x"],
    ] {
        assert_eq!(
            check_command(argv),
            CommandVerdict::Deny(CommandDenial::Unlisted {
                program: "git",
                subcommand: None,
            }),
            "argv {argv:?}"
        );
    }
}

#[test]
fn the_program_must_be_a_bare_name() {
    let empty: [&str; 0] = [];
    assert_eq!(
        check_command(&empty),
        CommandVerdict::Deny(CommandDenial::Empty)
    );
    for program in ["", "/usr/bin/cat", "./cat", "bin/cat", "cat/"] {
        assert_eq!(
            check_command(&[program, "README.md"]),
            CommandVerdict::Deny(CommandDenial::NotBareName(program)),
            "program {program:?}"
        );
    }
}

#[test]
fn a_program_with_subcommands_needs_one() {
    assert_eq!(
        check_command(&["cargo"]),
        CommandVerdict::Deny(CommandDenial::Unlisted {
            program: "cargo",
            subcommand: None,
        })
    );
    assert_eq!(
        check_command(&["cargo", "install", "ripgrep"]),
        CommandVerdict::Deny(CommandDenial::Unlisted {
            program: "cargo",
            subcommand: Some("install"),
        })
    );
}

#[test]
fn the_program_and_the_subcommand_match_exactly() {
    for argv in [
        &["Cargo", "build"][..],
        &["cargo", "Build"],
        &["cargo", "b"],
        &["cat ", "README.md"],
        &["git", "diff "],
    ] {
        assert_eq!(
            check_command(argv).policy(),
            PolicyVerdict::Deny,
            "argv {argv:?}"
        );
    }
}

#[test]
fn a_denied_argument_wins_over_review() {
    for argv in [
        &["sed", "-i", "s/a/b/", "README.md"][..],
        &["sed", "-ni", "s/a/b/p", "README.md"],
        &["sed", "-i.bak", "s/a/b/", "README.md"],
        &["sed", "--in-place", "s/a/b/", "README.md"],
        &["sed", "--in=.bak", "s/a/b/", "README.md"],
        &["sed", "--in-pl", "s/a/b/", "README.md"],
        &["sed", "-f", "script.sed", "README.md"],
        &["sed", "-nf", "script.sed", "README.md"],
        &["sed", "--file=script.sed", "README.md"],
    ] {
        assert_eq!(
            check_command(argv).policy(),
            PolicyVerdict::Deny,
            "argv {argv:?}"
        );
    }
}

#[test]
fn a_denied_argument_counts_wherever_it_stands() {
    // After `--`, and as the value of another option: the check fails closed.
    for argv in [
        &["rg", "-e", "-z", "src"][..],
        &["rg", "--", "--pre", "src"],
        &["cargo", "test", "--", "--config"],
        &["cargo", "clippy", "--", "-C", "linker=sh"],
        &["cargo", "clippy", "--all-targets", "--", "@flags.txt"],
        &["cargo", "clippy", "--", "-Dwarnings"],
        &["cargo", "build", "-Zunstable-options"],
        &["rg", "-iz", "x", "src"],
        &["cargo", "doc", "--open"],
        &["find", ".", "-name", "x", "-fprintf", "out", "%p"],
    ] {
        assert_eq!(
            check_command(argv).policy(),
            PolicyVerdict::Deny,
            "argv {argv:?}"
        );
    }
}

#[test]
fn harmless_arguments_close_to_a_denied_one_are_allowed() {
    for argv in [
        &["cargo", "test", "--", "--nocapture"][..],
        &["cargo", "test", "--", "--test-threads=1"],
        &["cargo", "test", "--color=never"],
        &["cargo", "clippy", "--all-targets", "--fix", "--allow-dirty"],
        &["cargo", "build", "--message-format=json"],
        &["rg", "--pre-glob", "*.gz", "x", "src"],
        &["rg", "--pretty", "--hidden", "x", "src"],
        &["rg", "-n", "x", "src"],
        &["cargo", "doc", "--no-deps", "--document-private-items"],
        &["find", ".", "-name", "*.rs", "-print", "-printf", "%p\n"],
        &["head", "-n", "20", "README.md"],
        &["cat", "-"],
    ] {
        assert_eq!(
            check_command(argv).policy(),
            PolicyVerdict::Allow,
            "argv {argv:?}"
        );
    }
    assert_eq!(
        check_command(&["sed", "-n", "--follow-symlinks", "1,5p", "README.md"]).policy(),
        PolicyVerdict::Review
    );
}

#[test]
fn the_verdict_gives_the_policy_verdict() {
    assert_eq!(
        CommandVerdict::Allow(rule_of("cat", None)).policy(),
        PolicyVerdict::Allow
    );
    assert_eq!(
        CommandVerdict::Review(rule_of("sed", None)).policy(),
        PolicyVerdict::Review
    );
    assert_eq!(
        CommandVerdict::Deny(CommandDenial::Empty).policy(),
        PolicyVerdict::Deny
    );
}

#[test]
fn each_denial_says_why() {
    assert_eq!(
        CommandDenial::Empty.to_string(),
        "the command names no program"
    );
    assert_eq!(
        CommandDenial::NotBareName("./cat").to_string(),
        r#"program "./cat" is not a bare name without `/`"#
    );
    assert_eq!(
        CommandDenial::Unlisted {
            program: "curl",
            subcommand: None,
        }
        .to_string(),
        r#"no rule of the command allowlist allows "curl""#
    );
    assert_eq!(
        CommandDenial::Unlisted {
            program: "git",
            subcommand: Some("push"),
        }
        .to_string(),
        r#"no rule of the command allowlist allows "git" "push""#
    );
    assert_eq!(
        CommandDenial::Argument {
            rule: rule_of("cargo", Some("build")),
            argument: "--config=x",
            denied: "--config",
        }
        .to_string(),
        r#"`cargo build` denies argument "--config=x": it matches "--config""#
    );
}

#[test]
fn the_list_has_one_rule_per_command() {
    for (index, rule) in COMMAND_ALLOWLIST.iter().enumerate() {
        assert!(
            !rule.program.is_empty() && !rule.program.contains(['/', ' ']),
            "`{rule}`: the program should be a bare name"
        );
        assert!(
            COMMAND_ALLOWLIST[index + 1..]
                .iter()
                .all(|other| (other.program, other.subcommand) != (rule.program, rule.subcommand)),
            "`{rule}` should appear once"
        );
        assert!(
            COMMAND_ALLOWLIST
                .iter()
                .all(|other| other.program != rule.program
                    || other.subcommand.is_some() == rule.subcommand.is_some()),
            "`{}` should have one rule with no subcommand, or rules with a subcommand each",
            rule.program
        );
        for (position, denied) in rule.denied.iter().enumerate() {
            assert!(
                !rule.denied[position + 1..].contains(denied),
                "`{rule}`: {denied:?} should appear once"
            );
        }
    }
}
