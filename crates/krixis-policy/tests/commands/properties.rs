// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Property tests of the command allowlist.

use krixis_core::gate::PolicyVerdict;
use krixis_policy::{COMMAND_ALLOWLIST, CommandDenial, CommandRule, CommandVerdict, check_command};
use proptest::prelude::{BoxedStrategy, Strategy};
use proptest::sample::{Index, select};
use proptest::{collection, prop_assert, prop_assert_eq, proptest};

/// A rule of the allowlist.
fn rule() -> BoxedStrategy<&'static CommandRule> {
    select(COMMAND_ALLOWLIST.iter().collect::<Vec<_>>()).boxed()
}

/// Any argument: options, values, `--` and Unicode included.
fn argument() -> BoxedStrategy<String> {
    "(-{0,2})[a-zA-Z0-9=_.,/*+:-]{0,8}|\\PC{0,4}".boxed()
}

/// An argument that is no option: it does not start with `-`.
fn operand() -> BoxedStrategy<String> {
    "[a-zA-Z0-9_.,/*+:=][a-zA-Z0-9=_.,/*+:-]{0,8}".boxed()
}

/// The program and the subcommand of `rule`, then `arguments`.
fn argv_of(rule: &CommandRule, arguments: Vec<String>) -> Vec<String> {
    let mut argv = vec![rule.program.to_owned()];
    argv.extend(rule.subcommand.map(str::to_owned));
    argv.extend(arguments);
    argv
}

proptest! {
    #[test]
    fn an_unlisted_program_is_denied(
        program in "[a-z][a-z0-9_-]{0,10}".prop_filter("the program is unlisted", |program| {
            COMMAND_ALLOWLIST.iter().all(|rule| rule.program != program)
        }),
        arguments in collection::vec(argument(), 0..6),
    ) {
        let mut argv = vec![program.clone()];
        argv.extend(arguments);
        prop_assert_eq!(
            check_command(&argv),
            CommandVerdict::Deny(CommandDenial::Unlisted { program: &program, subcommand: None })
        );
    }

    #[test]
    fn a_program_that_holds_a_slash_is_denied(
        before in "[a-z.]{0,6}",
        after in "[a-z.]{0,6}",
        arguments in collection::vec(argument(), 0..6),
    ) {
        let program = format!("{before}/{after}");
        let mut argv = vec![program.clone()];
        argv.extend(arguments);
        prop_assert_eq!(
            check_command(&argv),
            CommandVerdict::Deny(CommandDenial::NotBareName(&program))
        );
    }

    #[test]
    fn operands_keep_the_verdict_of_the_rule(
        rule in rule(),
        arguments in collection::vec(operand(), 0..6),
    ) {
        let argv = argv_of(rule, arguments);
        let expected = if rule.review {
            CommandVerdict::Review(rule)
        } else {
            CommandVerdict::Allow(rule)
        };
        prop_assert_eq!(check_command(&argv), expected);
    }

    #[test]
    fn a_denied_argument_anywhere_denies_the_command(
        rule in rule().prop_filter("the rule denies an argument", |rule| !rule.denied.is_empty()),
        arguments in collection::vec(argument(), 0..6),
        entry in proptest::arbitrary::any::<Index>(),
        position in proptest::arbitrary::any::<Index>(),
    ) {
        let denied = rule.denied[entry.index(rule.denied.len())];
        let mut arguments = arguments;
        arguments.insert(position.index(arguments.len() + 1), denied.to_owned());
        let argv = argv_of(rule, arguments);
        let verdict = check_command(&argv);
        prop_assert!(
            matches!(verdict, CommandVerdict::Deny(CommandDenial::Argument { rule: matched, .. }) if matched == rule),
            "argv {argv:?} should be denied by `{rule}`, not {verdict:?}"
        );
    }

    #[test]
    fn more_arguments_never_lift_a_denial(
        program in "[a-z]{1,6}",
        first in argument(),
        arguments in collection::vec(argument(), 0..4),
        more in collection::vec(argument(), 0..4),
    ) {
        let mut argv = vec![program, first];
        argv.extend(arguments);
        if check_command(&argv).policy() == PolicyVerdict::Deny {
            argv.extend(more);
            prop_assert_eq!(check_command(&argv).policy(), PolicyVerdict::Deny);
        }
    }
}
