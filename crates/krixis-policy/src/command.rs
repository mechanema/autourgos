// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The command allowlist: section 7 of the specification, "Command Allowlist".

use core::fmt;

use krixis_core::gate::PolicyVerdict;

/// The arguments that every rule of `cargo` denies.
const CARGO: &[&str] = &["--config", "-Z", "--manifest-path"];

/// The arguments that the rule of `cargo clippy` denies: `--` passes the arguments after it to the
/// compiler.
const CARGO_CLIPPY: &[&str] = &["--config", "-Z", "--manifest-path", "--"];

/// The arguments that the rule of `cargo doc` denies.
const CARGO_DOC: &[&str] = &["--config", "-Z", "--manifest-path", "--open"];

/// One rule of the command allowlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommandRule {
    /// The program: a bare name, without `/`, that the sandbox looks up in `PATH`.
    pub program: &'static str,
    /// The subcommand: the first argument, when the rule names one.
    pub subcommand: Option<&'static str>,
    /// The denied arguments, in one of four forms:
    ///
    /// - `--name` denies the long option, with its value after `=`, and each abbreviation of it.
    /// - `-x`, one character, denies the short option `x` in any group of short options.
    /// - `-name`, several characters, denies the argument `-name` exactly.
    /// - `--` denies the argument `--` exactly: the arguments after it go to another program.
    pub denied: &'static [&'static str],
    /// Whether the tool watchdog decides if the command runs.
    pub review: bool,
}

impl fmt::Display for CommandRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.subcommand {
            Some(subcommand) => write!(f, "{} {subcommand}", self.program),
            None => f.write_str(self.program),
        }
    }
}

/// The command allowlist: the commands that the Coder may run in the sandbox.
///
/// Each group of rules is a row of the table of section 7, "Command Allowlist", in its order. A
/// command that no rule matches is denied. A program has one rule with no subcommand, or rules with
/// a subcommand each, never both.
pub static COMMAND_ALLOWLIST: [CommandRule; 18] = [
    rule("cat", None, &[], false),
    rule("grep", None, &[], false),
    rule("head", None, &[], false),
    rule("ls", None, &[], false),
    rule("tail", None, &[], false),
    rule("wc", None, &[], false),
    rule(
        "find",
        None,
        &[
            "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fls", "-fprint", "-fprint0",
            "-fprintf",
        ],
        false,
    ),
    rule(
        "rg",
        None,
        &["--pre", "--search-zip", "-z", "--hostname-bin"],
        false,
    ),
    rule("cargo", Some("build"), CARGO, false),
    rule("cargo", Some("check"), CARGO, false),
    rule("cargo", Some("fmt"), CARGO, false),
    rule("cargo", Some("metadata"), CARGO, false),
    rule("cargo", Some("run"), CARGO, false),
    rule("cargo", Some("test"), CARGO, false),
    rule("cargo", Some("tree"), CARGO, false),
    rule("cargo", Some("clippy"), CARGO_CLIPPY, false),
    rule("cargo", Some("doc"), CARGO_DOC, false),
    rule("sed", None, &["-i", "--in-place", "-f", "--file"], true),
];

/// A rule of the allowlist.
const fn rule(
    program: &'static str,
    subcommand: Option<&'static str>,
    denied: &'static [&'static str],
    review: bool,
) -> CommandRule {
    CommandRule {
        program,
        subcommand,
        denied,
        review,
    }
}

/// Why a command is denied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandDenial<'a> {
    /// The argv is empty: it names no program.
    Empty,
    /// The program is not a bare name: it is empty or holds `/`.
    NotBareName(&'a str),
    /// No rule matches the program and its subcommand.
    Unlisted {
        /// The program.
        program: &'a str,
        /// The first argument, when a rule of the program names a subcommand.
        subcommand: Option<&'a str>,
    },
    /// The rule of the command denies one of its arguments.
    Argument {
        /// The rule that matches the command.
        rule: &'static CommandRule,
        /// The first argument that the rule denies.
        argument: &'a str,
        /// The entry of [`CommandRule::denied`] that matches it.
        denied: &'static str,
    },
}

impl fmt::Display for CommandDenial<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the command names no program"),
            Self::NotBareName(program) => {
                write!(f, "program {program:?} is not a bare name without `/`")
            }
            Self::Unlisted {
                program,
                subcommand: Some(subcommand),
            } => write!(
                f,
                "no rule of the command allowlist allows {program:?} {subcommand:?}"
            ),
            Self::Unlisted {
                program,
                subcommand: None,
            } => write!(f, "no rule of the command allowlist allows {program:?}"),
            Self::Argument {
                rule,
                argument,
                denied,
            } => write!(
                f,
                "`{rule}` denies argument {argument:?}: it matches {denied:?}"
            ),
        }
    }
}

/// The verdict of the allowlist on one command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum CommandVerdict<'a> {
    /// The command runs.
    Allow(&'static CommandRule),
    /// The tool watchdog decides whether the command runs.
    Review(&'static CommandRule),
    /// The command does not run.
    Deny(CommandDenial<'a>),
}

impl CommandVerdict<'_> {
    /// The policy verdict of the tool call.
    pub const fn policy(&self) -> PolicyVerdict {
        match self {
            Self::Allow(_) => PolicyVerdict::Allow,
            Self::Review(_) => PolicyVerdict::Review,
            Self::Deny(_) => PolicyVerdict::Deny,
        }
    }
}

/// The verdict of [`COMMAND_ALLOWLIST`] on `argv`: the program, then its arguments.
///
/// 1. The program must be a bare name, without `/`.
/// 2. The rule of the program matches when it names no subcommand, or when its subcommand is the
///    first argument. An option before the subcommand, such as `git -c`, takes its place, so no
///    rule matches. A command that no rule matches is denied.
/// 3. Each argument after the program and the subcommand is checked against the denied arguments
///    of the rule, wherever it stands: after `--`, and as the value of another option. The first
///    denied argument denies the command, even when the rule asks for review.
/// 4. The rule asks for review, or allows the command.
pub fn check_command<S: AsRef<str>>(argv: &[S]) -> CommandVerdict<'_> {
    let Some((program, arguments)) = argv.split_first() else {
        return CommandVerdict::Deny(CommandDenial::Empty);
    };
    let program = program.as_ref();
    if program.is_empty() || program.contains('/') {
        return CommandVerdict::Deny(CommandDenial::NotBareName(program));
    }
    let first = arguments.first().map(AsRef::as_ref);
    let Some(rule) = COMMAND_ALLOWLIST.iter().find(|rule| {
        rule.program == program && rule.subcommand.is_none_or(|name| first == Some(name))
    }) else {
        let named = COMMAND_ALLOWLIST
            .iter()
            .any(|rule| rule.program == program && rule.subcommand.is_some());
        return CommandVerdict::Deny(CommandDenial::Unlisted {
            program,
            subcommand: first.filter(|_| named),
        });
    };
    let checked = if rule.subcommand.is_some() {
        arguments.get(1..).unwrap_or_default()
    } else {
        arguments
    };
    for argument in checked {
        let argument = argument.as_ref();
        if let Some(denied) = rule.denied.iter().find(|denied| denies(denied, argument)) {
            return CommandVerdict::Deny(CommandDenial::Argument {
                rule,
                argument,
                denied,
            });
        }
    }
    if rule.review {
        CommandVerdict::Review(rule)
    } else {
        CommandVerdict::Allow(rule)
    }
}

/// Whether the entry `denied` of a rule matches `argument`.
fn denies(denied: &str, argument: &str) -> bool {
    if let Some(long) = denied.strip_prefix("--").filter(|long| !long.is_empty()) {
        // `--name`, `--name=value`, or an abbreviation of `--name`. `--` alone is no option.
        let Some(given) = argument.strip_prefix("--") else {
            return false;
        };
        let name = given.split_once('=').map_or(given, |(name, _)| name);
        return !name.is_empty() && long.starts_with(name);
    }
    if let Some(short) = short_option(denied) {
        // `-x` in a group of short options, such as `-ni`.
        return argument
            .strip_prefix('-')
            .is_some_and(|group| !group.starts_with('-') && group.contains(short));
    }
    argument == denied
}

/// The character of a short option `-x`, if `denied` is one.
fn short_option(denied: &str) -> Option<char> {
    let mut chars = denied.strip_prefix('-')?.chars();
    match (chars.next(), chars.next()) {
        (Some(short), None) if short != '-' => Some(short),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{COMMAND_ALLOWLIST, denies, short_option};

    #[test]
    fn every_denied_entry_has_one_of_the_four_forms() {
        for rule in &COMMAND_ALLOWLIST {
            for denied in rule.denied {
                let long = denied
                    .strip_prefix("--")
                    .is_some_and(|name| !name.is_empty() && !name.contains('='));
                let short = short_option(denied).is_some();
                let word = denied.len() > 2
                    && denied.starts_with('-')
                    && !denied.starts_with("--")
                    && !denied.contains('=');
                let end_of_options = *denied == "--";
                assert!(
                    long || short || word || end_of_options,
                    "`{rule}`: {denied:?} should be `--name`, `-x`, `-name` or `--`"
                );
            }
        }
    }

    #[test]
    fn a_long_option_matches_its_value_and_its_abbreviations() {
        for argument in ["--config", "--config=a=b", "--con", "--c=x"] {
            assert!(denies("--config", argument), "{argument:?} should match");
        }
        for argument in ["--", "--=x", "--color", "--configx", "config", "-config"] {
            assert!(
                !denies("--config", argument),
                "{argument:?} should not match"
            );
        }
    }

    #[test]
    fn a_short_option_matches_in_a_group() {
        for argument in ["-i", "-ni", "-i.bak", "-Ei"] {
            assert!(denies("-i", argument), "{argument:?} should match");
        }
        for argument in ["-", "--in-place", "i", "-n", "--", "-I"] {
            assert!(!denies("-i", argument), "{argument:?} should not match");
        }
    }

    #[test]
    fn a_word_matches_exactly() {
        assert!(denies("-exec", "-exec"));
        for argument in ["-execdir", "-exe", "--exec", "exec", "-e"] {
            assert!(!denies("-exec", argument), "{argument:?} should not match");
        }
    }

    #[test]
    fn the_end_of_options_matches_exactly() {
        assert!(denies("--", "--"));
        for argument in ["--x", "--=", "-", "---", "x"] {
            assert!(!denies("--", argument), "{argument:?} should not match");
        }
    }
}
