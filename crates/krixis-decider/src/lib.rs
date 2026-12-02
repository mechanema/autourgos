// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Decision Model trait of Krixis, with its mock and its provider adapters.
//!
//! The [`Decider`] trait takes a [`Rubric`] and a [`Context`], and returns a [`DecisionRecord`]:
//! one answer and one confidence for each question of the rubric, or the reason the answer is
//! unreadable. It does not pick the band of an answer nor the verdict of the gate: `krixis-policy`
//! does, from the record and the thresholds (`docs/specification.md`, section 7, "Decision Gates").
//!
//! Two deciders ship today:
//!
//! - [`MockDecider`] answers from a script, for tests and the local mode.
//! - [`FallbackDecider`] asks a generative model, with constrained decoding on a JSON Schema whose
//!   answers are `enum` values. It reaches the model through a [`Transport`], so that tests run on
//!   recorded replies, with no network.
//!
//! Provider adapters, such as Jev, are written only after reading the provider's published API
//! contract (`docs/specification.md`, section 4, "Decision Providers").
//!
//! Each record carries a [`CacheKey`]: the SHA-256 hash of the canonical JSON of the provider, the
//! model, the model version, the whole rubric and the context.
//!
//! Target: Wasm (`wasm32-unknown-unknown`). The crate reads no clock, draws no random number and
//! starts no runtime, so the local mode can also run it natively.

extern crate alloc;

mod cache_key;
mod canonical;
mod context;
mod decider;
mod fallback;
mod mock;
mod reading;
mod record;
mod rubric;

pub use cache_key::{CacheKey, CacheKeyError};
pub use canonical::CanonicalJsonError;
pub use context::Context;
pub use decider::{DecideError, Decider};
pub use fallback::{FallbackDecider, Generation, GenerationRequest, Transport, TransportError};
pub use mock::MockDecider;
pub use record::{
    Answer, Confidence, DecisionRecord, Provider, QuestionRecord, Response, Score,
    UnreadableReason, ValueError,
};
pub use rubric::{
    Expectation, Gate, MinScore, Question, QuestionId, Rubric, RubricError, RubricVersion,
};
