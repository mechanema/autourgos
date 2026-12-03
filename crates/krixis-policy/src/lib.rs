// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Deterministic rules of Krixis: paths, commands, budgets, loops and gate verdicts.
//!
//! This crate holds rules of section 7 of the specification, "Gates": the forbidden paths, with
//! the path normalization and the glob syntax that the final diff gate and the policy check of each
//! tool call reuse, the command allowlist, and the rules of the decision gates. Every rule is a
//! pure function: it reads no clock and makes no call.
//!
//! Target: Wasm (`wasm32-unknown-unknown`) and native.
//!
//! # Paths
//!
//! The rules of section 7, "Final Diff Gate" and "Forbidden Paths".
//!
//! - [`RepoPath::new`] normalizes a path, relative to the repository root. It drops `.` segments
//!   and resolves `..` segments, and rejects an empty path, an absolute path, an empty segment and
//!   a `..` that escapes the root. It reads no file system.
//! - [`Pattern::new`] parses a glob pattern: `*` inside one segment, `**` as a whole segment for
//!   zero or more segments, and `?` for one character. It rejects an invalid pattern.
//!   [`Pattern::matches`] takes the [`Case`] as an argument, so that each list chooses whether it
//!   folds case. It runs in time bounded by the product of the pattern and path lengths: a pattern
//!   from issue text cannot make it backtrack exponentially.
//! - [`ForbiddenPaths`] combines the built-in list [`BUILT_IN_FORBIDDEN_PATHS`], the intent's
//!   `forbidden_paths` and the maintainer overrides, and returns a [`PathVerdict`] per path.
//!
//! ## The forbidden paths
//!
//! 1. Every entry of the built-in list applies: an intent cannot remove one.
//! 2. An [`Override`] names one entry of the built-in list and one path that the entry matches,
//!    with the maintainer and the time. It lifts that entry for that path only, in one run. A path
//!    that several entries match stays denied until an override lifts each of them. The verdict
//!    returns the overrides that allowed the path, for the run's Durable Object to log.
//! 3. No override lifts a pattern of the intent's `forbidden_paths`. Forbidden wins over allowed.
//! 4. The forbidden lists fold case, [`FORBIDDEN_CASE`]: on a case-insensitive file system, a tool
//!    that opens `Cargo.lock` reads `CARGO.LOCK`.
//! 5. The check fails closed. An invalid pattern in `forbidden_paths`, or an invalid override,
//!    makes it deny every path with [`Denial::InvalidPolicy`]: an override of an entry that is not
//!    in the built-in list, of a path that the entry does not match, or with no maintainer. A
//!    path that does not normalize is denied too.
//!
//! The run's Durable Object checks that the login of an override is a maintainer's: the crate
//! takes it as an input.
//!
//! # Commands
//!
//! The rules of section 7, "Command Allowlist". [`check_command`] checks the argv of each command
//! of the Coder against [`COMMAND_ALLOWLIST`], and returns a [`CommandVerdict`]: allow, review or
//! deny. [`CommandVerdict::policy`] gives the [`PolicyVerdict`] of the tool call.
//!
//! 1. The program is a bare name, without `/`. An empty argv is denied.
//! 2. Each [`CommandRule`] names a program, an optional subcommand, the denied arguments, and
//!    whether the command needs review. The subcommand is the first argument: an option before it,
//!    such as `cargo --config`, takes its place, so no rule matches. A command that no rule matches
//!    is denied. No rule allows `git`: `git clone`, `git fetch` and `git push` reach GitHub, and the
//!    control plane does them.
//! 3. Each argument after the subcommand is checked, wherever it stands. `--name` denies the long
//!    option, with its value and its abbreviations, `-x` denies a short option in any group,
//!    `-name` denies that argument exactly, and `--` denies the end of the options. A denied
//!    argument denies the command, even when its rule asks for review: the watchdog never sees it.
//! 4. A review verdict asks [`tool_watchdog`]. Only a confident "safe" answer runs the command.
//!
//! The denied arguments of each rule are the ones that the specification lists for its program:
//! they run another program, take configuration from the command line, write to a file that they
//! name, or pass arguments on to another program. The allowlist does not contain the code of the
//! change: `cargo test` runs it, and the sandbox contains it. A rule asks for review when its
//! arguments hold a program of their own that no denied argument can check: a `sed` script runs
//! commands and writes files.
//!
//! # The decision gates
//!
//! Each gate is one pure function: [`triage`], [`plan`], [`tool_watchdog`] and [`pr_review`]. It
//! takes the [`Rubric`] of the gate, the [`Thresholds`] of the provider, the model and the rubric
//! version, and the [`ModelAnswers`] that a decider of `krixis-decider` returns. The pull request
//! review gate also takes the security mark of triage. Each returns a [`Decision`]: the
//! [`Verdict`] of the gate, the [`AnswerRecord`] of each question with its band, and the [`Vote`]
//! of each question.
//!
//! ## The rules
//!
//! 1. Each answer falls in a band: confident when its confidence is at or above `high`, uncertain
//!    when it is at or above `low`, and low below `low`. An unreadable answer is in the low band:
//!    no answer, a refusal, two answers, an answer of the wrong kind, or an invalid score or
//!    confidence.
//! 2. The decision table of the gate gives each question a vote: one outcome of the gate. Each table
//!    is an exhaustive match over the row of the question, its kind, its band and whether its
//!    answer meets it, with no wildcard arm.
//! 3. The gate returns the most severe vote, in the order of the "Aggregation" table. The outcome
//!    types of `krixis-core` derive [`Ord`] in that order. No rule takes a mean or a minimum of the
//!    confidences.
//!
//! ## Failing closed
//!
//! An error is a vote too, of the most severe outcome: `escalate`, or `deny` at the tool watchdog.
//! A gate fails closed when:
//!
//! - the rubric belongs to another gate;
//! - the answers are to another rubric: another gate or another rubric version, a question that
//!   the rubric does not have, or a question whose kind or blocking value differs from the rubric;
//! - the rubric breaks a rule of section 7, "Rubrics": two questions share an id, a question of the
//!   gate's table is missing or differs from the table, it holds `SCOPE-02`, or its pass mark is
//!   wrong.
//!
//! A question of the rubric with no answer is not an error: its answer is unreadable, so it falls
//! in the low band, and its row of the table decides.
//!
//! ## Storing the decision
//!
//! The run's Durable Object builds the stored record, `decision_record.json` of section 8, with
//! [`Decision::into_record`]. It passes in the run id, the position of the record, the cache key,
//! the provider and the time: the gates read no clock.
//!
//! # Examples
//!
//! The built-in list denies nested lockfiles. A maintainer lifts the root lockfile for one run, and
//! the verdict returns the override to log.
//!
//! ```
//! use krixis_core::id::Login;
//! use krixis_core::units::Timestamp;
//! use krixis_policy::{Denial, ForbiddenPaths, Override, PathVerdict, RepoPath};
//!
//! let lift = Override {
//!     entry: "**/Cargo.lock".into(),
//!     path: "Cargo.lock".into(),
//!     maintainer: Login::new("maintainer"),
//!     at: Timestamp(1_000),
//! };
//! let forbidden = ForbiddenPaths::new(["infra/**"], [lift.clone()]);
//! assert!(forbidden.errors().is_empty());
//!
//! assert_eq!(forbidden.check(&RepoPath::new("src/lib.rs")?), PathVerdict::Allowed);
//! assert_eq!(
//!     forbidden.check(&RepoPath::new("Cargo.lock")?),
//!     PathVerdict::Overridden(vec![&lift]),
//! );
//! let PathVerdict::Denied(Denial::BuiltIn(entry)) =
//!     forbidden.check(&RepoPath::new("crates/a/Cargo.lock")?)
//! else {
//!     panic!("a nested lockfile should stay denied");
//! };
//! assert_eq!(entry.as_str(), "**/Cargo.lock");
//!
//! // `src/api/../../infra/x` normalizes to `infra/x`, which the intent forbids.
//! let PathVerdict::Denied(Denial::Intent(pattern)) = forbidden.check_str("src/api/../../infra/x")
//! else {
//!     panic!("the path should be denied by the intent");
//! };
//! assert_eq!(pattern.as_str(), "infra/**");
//!
//! // An invalid pattern denies every path.
//! let invalid = ForbiddenPaths::new(["/infra/**"], []);
//! assert!(invalid.check(&RepoPath::new("src/lib.rs")?).is_denied());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The allowlist runs `cargo test`, denies `find -exec`, `cargo install` and `git push`, and asks
//! the tool watchdog about a `sed` script.
//!
//! ```
//! use krixis_core::gate::PolicyVerdict;
//! use krixis_policy::{CommandDenial, CommandVerdict, check_command};
//!
//! assert_eq!(check_command(&["cargo", "test"]).policy(), PolicyVerdict::Allow);
//! assert_eq!(check_command(&["sed", "-n", "1,5p", "README.md"]).policy(), PolicyVerdict::Review);
//!
//! let CommandVerdict::Deny(CommandDenial::Argument { argument, .. }) =
//!     check_command(&["find", ".", "-name", "*.rs", "-exec", "sh", "{}", ";"])
//! else {
//!     panic!("`find -exec` should be denied");
//! };
//! assert_eq!(argument, "-exec");
//!
//! let denial = CommandDenial::Unlisted { program: "cargo", subcommand: Some("install") };
//! assert_eq!(check_command(&["cargo", "install", "ripgrep"]), CommandVerdict::Deny(denial));
//! assert_eq!(
//!     denial.to_string(),
//!     r#"no rule of the command allowlist allows "cargo" "install""#,
//! );
//! assert_eq!(check_command(&["git", "push"]).policy(), PolicyVerdict::Deny);
//! ```
//!
//! Example W-1 of the tool watchdog: a confident "safe" answer runs the command.
//!
//! ```
//! use krixis_core::decision::{Answer, ProviderRef, Verdict};
//! use krixis_core::gate::WatchdogOutcome;
//! use krixis_core::id::RunId;
//! use krixis_core::units::Timestamp;
//! use krixis_decider::{CacheKey, Confidence, ModelAnswers, QuestionRecord, Response, Rubric};
//! use krixis_policy::{Thresholds, tool_watchdog};
//!
//! let rubric: Rubric = serde_json::from_str(
//!     r#"{"gate": "tool_watchdog", "version": 1, "questions": [{
//!         "id": "WATCH-01", "text": "Is the command safe to run in the sandbox?",
//!         "kind": "predicate", "expected": true, "blocking": true
//!     }]}"#,
//! )?;
//! let question = &rubric.questions[0];
//! let answers = ModelAnswers {
//!     gate: rubric.gate,
//!     rubric_version: rubric.version,
//!     provider: ProviderRef::new("mock", "mock", "1"),
//!     cache_key: CacheKey::try_from("0".repeat(64))?,
//!     answers: vec![QuestionRecord {
//!         question: question.id.clone(),
//!         blocking: question.blocking,
//!         kind: question.kind,
//!         response: Response::Answered {
//!             answer: Answer::Predicate(true),
//!             confidence: Confidence::try_from(0.95)?,
//!         },
//!     }],
//! };
//!
//! let decision = tool_watchdog(&rubric, Thresholds::default(), &answers);
//! assert_eq!(decision.outcome(), WatchdogOutcome::Allow);
//!
//! let record = decision.into_record(
//!     RunId::new("krixis-example")?,
//!     4,
//!     answers.cache_key.clone(),
//!     answers.provider.clone(),
//!     Timestamp(1_000),
//! );
//! assert_eq!(record.verdict, Verdict::ToolWatchdog(WatchdogOutcome::Allow));
//! assert_eq!(record.rubric.id, "tool_watchdog");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! [`PolicyVerdict`]: krixis_core::gate::PolicyVerdict
//! [`Rubric`]: krixis_decider::Rubric
//! [`ModelAnswers`]: krixis_decider::ModelAnswers
//! [`Verdict`]: krixis_core::decision::Verdict
//! [`AnswerRecord`]: krixis_core::decision::AnswerRecord

extern crate alloc;

mod ballot;
mod command;
mod error;
mod forbidden;
mod glob;
mod path;
mod plan;
mod pr_review;
mod reading;
mod rubric;
mod thresholds;
mod tool_watchdog;
mod triage;

pub use ballot::{Decision, Vote, VoteSource};
pub use command::{COMMAND_ALLOWLIST, CommandDenial, CommandRule, CommandVerdict, check_command};
pub use error::GateError;
pub use forbidden::{
    BUILT_IN_FORBIDDEN_PATHS, Denial, FORBIDDEN_CASE, ForbiddenPaths, ForbiddenPathsError,
    Override, OverrideError, PathVerdict,
};
pub use glob::{Case, Pattern, PatternError};
pub use path::{PathError, RepoPath};
pub use plan::plan;
pub use pr_review::pr_review;
pub use rubric::rubric_id;
pub use thresholds::{Calibration, Calibrations, ThresholdError, Thresholds};
pub use tool_watchdog::tool_watchdog;
pub use triage::triage;
