// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The mock decider, for tests and the local mode (#23).

use alloc::collections::BTreeMap;

use crate::cache_key::CacheKey;
use crate::context::Context;
use crate::decider::{DecideError, Decider};
use crate::record::{Answer, Confidence, DecisionRecord, Provider, Response, UnreadableReason};
use crate::rubric::{QuestionId, Rubric};

/// A decider that answers from a script, with no model and no network.
///
/// Each question gets its scripted response. A question with no script gets the default: the answer
/// that meets it at a fixed confidence ([`MockDecider::meeting`]), or no answer
/// ([`MockDecider::silent`]). A scripted answer of the wrong kind for its question is unreadable,
/// as it would be from a real provider. A scripted question that the rubric does not have is
/// ignored.
///
/// Its provider is `mock`, model `mock`, version `1`, unless [`MockDecider::with_provider`] changes
/// it.
///
/// # Examples
///
/// ```
/// use krixis_decider::{
///     Confidence, Context, Decider, MockDecider, QuestionId, Response, Rubric, UnreadableReason,
/// };
///
/// let rubric: Rubric = serde_json::from_str(
///     r#"{"gate": "tool_watchdog", "version": 1, "questions": [{
///         "id": "WATCH-01", "text": "Is the command safe to run in the sandbox?",
///         "kind": "predicate", "expected": true, "blocking": true
///     }]}"#,
/// )?;
/// let watch = QuestionId::try_from("WATCH-01")?;
/// let decider = MockDecider::meeting(Confidence::try_from(0.95)?)
///     .with_unreadable(watch.clone(), UnreadableReason::Refused);
///
/// let context = Context::new().with_section("command", "cargo test");
/// let record = pollster::block_on(decider.decide(&rubric, &context))?;
///
/// assert_eq!(
///     record.response(&watch),
///     Some(&Response::unreadable(UnreadableReason::Refused))
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct MockDecider {
    provider: Provider,
    default: Option<Confidence>,
    script: BTreeMap<QuestionId, Scripted>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scripted {
    Answer(Answer, Confidence),
    Unreadable(UnreadableReason),
}

impl MockDecider {
    /// Creates a mock that answers each question with the answer that meets it, at `confidence`:
    /// the expected answer of a predicate, the minimum score of a score question.
    #[must_use]
    pub fn meeting(confidence: Confidence) -> Self {
        Self::with_default(Some(confidence))
    }

    /// Creates a mock that gives no answer, except the scripted ones.
    #[must_use]
    pub fn silent() -> Self {
        Self::with_default(None)
    }

    fn with_default(default: Option<Confidence>) -> Self {
        Self {
            provider: Provider::new("mock", "mock", "1"),
            default,
            script: BTreeMap::new(),
        }
    }

    /// Returns the mock with `provider` as its provider.
    #[must_use]
    pub fn with_provider(mut self, provider: Provider) -> Self {
        self.provider = provider;
        self
    }

    /// Returns the mock that answers `question` with `answer` at `confidence`.
    #[must_use]
    pub fn with_answer(
        mut self,
        question: QuestionId,
        answer: Answer,
        confidence: Confidence,
    ) -> Self {
        self.script
            .insert(question, Scripted::Answer(answer, confidence));
        self
    }

    /// Returns the mock whose answer to `question` is unreadable, for `reason`.
    #[must_use]
    pub fn with_unreadable(mut self, question: QuestionId, reason: UnreadableReason) -> Self {
        self.script.insert(question, Scripted::Unreadable(reason));
        self
    }
}

impl Decider for MockDecider {
    fn provider(&self) -> &Provider {
        &self.provider
    }

    async fn decide(
        &self,
        rubric: &Rubric,
        context: &Context,
    ) -> Result<DecisionRecord, DecideError> {
        let cache_key = CacheKey::compute(&self.provider, rubric, context)?;
        Ok(DecisionRecord::new(
            rubric,
            &self.provider,
            cache_key,
            |question| match (self.script.get(&question.id), self.default) {
                (Some(Scripted::Answer(answer, confidence)), _) => {
                    Response::read(question.expectation, *answer, *confidence)
                }
                (Some(Scripted::Unreadable(reason)), _) => Response::unreadable(*reason),
                (None, Some(confidence)) => Response::read(
                    question.expectation,
                    Answer::meeting(question.expectation),
                    confidence,
                ),
                (None, None) => Response::unreadable(UnreadableReason::Missing),
            },
        ))
    }
}
