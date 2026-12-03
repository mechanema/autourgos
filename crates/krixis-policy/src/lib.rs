// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Deterministic rules of Krixis: paths, commands, budgets, loops and gate verdicts.
//!
//! This crate holds the rules of the decision gates of section 7 of the specification, "Decision
//! Gates". Every rule is a pure function: it reads no clock and makes no call.
//!
//! Target: Wasm (`wasm32-unknown-unknown`) and native.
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
//! [`Rubric`]: krixis_decider::Rubric
//! [`ModelAnswers`]: krixis_decider::ModelAnswers
//! [`Verdict`]: krixis_core::decision::Verdict
//! [`AnswerRecord`]: krixis_core::decision::AnswerRecord

extern crate alloc;

mod ballot;
mod error;
mod plan;
mod pr_review;
mod reading;
mod rubric;
mod thresholds;
mod tool_watchdog;
mod triage;

pub use ballot::{Decision, Vote, VoteSource};
pub use error::GateError;
pub use plan::plan;
pub use pr_review::pr_review;
pub use rubric::rubric_id;
pub use thresholds::{Calibration, Calibrations, ThresholdError, Thresholds};
pub use tool_watchdog::tool_watchdog;
pub use triage::triage;
