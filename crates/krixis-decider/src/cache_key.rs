// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The decision cache key (`docs/specification.md`, section 4, "Decision Providers").

use alloc::string::String;
use core::fmt;

use krixis_core::decision::ProviderRef;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::canonical::{CanonicalJsonError, to_canonical_json};
use crate::context::Context;
use crate::rubric::Rubric;

/// The length of a cache key: a SHA-256 hash in hexadecimal.
const LENGTH: usize = 64;

/// A string that is not a cache key.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a SHA-256 hash in lower-case hexadecimal")]
pub struct CacheKeyError(String);

/// The decision cache key: the SHA-256 hash, in lower-case hexadecimal, of the canonical JSON of
/// the provider, the model, the model version, the whole rubric and the context.
///
/// The hashed JSON is the object `{"context": ..., "provider": ..., "rubric": ...}`, in the
/// canonical form of RFC 8785 (see [`CanonicalJsonError`]). The provider holds the provider name,
/// the model name and the model version. The rubric is hashed whole, its gate and version included,
/// so that a changed question changes the key even when the version was not raised.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CacheKey(String);

#[derive(Serialize)]
struct KeyInput<'input> {
    provider: &'input ProviderRef,
    rubric: &'input Rubric,
    context: &'input Context,
}

impl CacheKey {
    /// Computes the cache key of asking `rubric` about `context` to the Decision Model of
    /// `provider`.
    ///
    /// # Errors
    ///
    /// Returns [`CanonicalJsonError`] when the input has no canonical JSON form. The rubric, the
    /// provider and the context only hold strings, booleans and small integers, so this does not
    /// happen with the types of this crate.
    pub fn compute(
        provider: &ProviderRef,
        rubric: &Rubric,
        context: &Context,
    ) -> Result<Self, CanonicalJsonError> {
        const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

        let canonical = to_canonical_json(&KeyInput {
            provider,
            rubric,
            context,
        })?;
        let digest = Sha256::digest(canonical.as_bytes());
        let mut key = String::with_capacity(LENGTH);
        for byte in digest.as_slice() {
            key.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            key.push(char::from(HEX_DIGITS[usize::from(byte & 0xf)]));
        }
        Ok(Self(key))
    }

    /// Returns the key as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CacheKey {
    type Error = CacheKeyError;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        let is_hash = key.len() == LENGTH
            && key
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if is_hash {
            Ok(Self(key))
        } else {
            Err(CacheKeyError(key))
        }
    }
}

impl From<CacheKey> for String {
    fn from(key: CacheKey) -> Self {
        key.0
    }
}

impl fmt::Display for CacheKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use krixis_core::decision::{ProviderRef, RubricVersion};
    use proptest::prelude::{any, proptest};
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::CacheKey;
    use crate::canonical::to_canonical_json;
    use crate::context::Context;
    use crate::rubric::Rubric;

    fn rubric() -> Rubric {
        serde_json::from_value(json!({
            "gate": "tool_watchdog",
            "version": 1,
            "questions": [{"id": "WATCH-01", "text": "Is the command safe to run in the sandbox?",
                           "kind": "predicate", "expected": true, "blocking": true}]
        }))
        .expect("rubric should deserialize")
    }

    fn provider() -> ProviderRef {
        ProviderRef::new("mock", "mock", "1")
    }

    fn context() -> Context {
        Context::new().with_section("command", "cargo test")
    }

    fn key(provider: &ProviderRef, rubric: &Rubric, context: &Context) -> CacheKey {
        CacheKey::compute(provider, rubric, context).expect("cache key should compute")
    }

    #[test]
    fn hashes_the_canonical_json_of_the_provider_the_rubric_and_the_context() {
        let canonical = to_canonical_json(&json!({
            "context": {"command": "cargo test"},
            "provider": {"name": "mock", "model": "mock", "model_version": "1"},
            "rubric": {"gate": "tool_watchdog", "version": 1, "questions": [{
                "id": "WATCH-01", "text": "Is the command safe to run in the sandbox?",
                "kind": "predicate", "expected": true, "blocking": true
            }]}
        }))
        .expect("value should have a canonical form");

        assert_eq!(
            canonical,
            concat!(
                r#"{"context":{"command":"cargo test"},"#,
                r#""provider":{"model":"mock","model_version":"1","name":"mock"},"#,
                r#""rubric":{"gate":"tool_watchdog","#,
                r#""questions":[{"blocking":true,"expected":true,"#,
                r#""id":"WATCH-01","kind":"predicate","#,
                r#""text":"Is the command safe to run in the sandbox?"}],"version":1}}"#
            )
        );
        // The SHA-256 of the canonical JSON above, from `printf '%s' "$canonical" | shasum -a 256`.
        assert_eq!(
            key(&provider(), &rubric(), &context()).as_str(),
            "f86e1b3b393c869c4f92172fa9e72eb13809456548a42e643649c6a51ae30ec4"
        );
    }

    #[test]
    fn changes_with_the_provider_the_model_and_the_model_version() {
        let base = key(&provider(), &rubric(), &context());

        for other in [
            ProviderRef::new("fallback", "mock", "1"),
            ProviderRef::new("mock", "other", "1"),
            ProviderRef::new("mock", "mock", "2"),
        ] {
            assert_ne!(
                key(&other, &rubric(), &context()),
                base,
                "{other:?} should change the key"
            );
        }
    }

    #[test]
    fn changes_with_the_rubric_version_and_with_a_question() {
        let base = key(&provider(), &rubric(), &context());
        let mut next_version = rubric();
        next_version.version = RubricVersion::try_from(2).expect("2 should be a rubric version");
        let mut changed_question = rubric();
        changed_question.questions[0].blocking = false;

        assert_ne!(key(&provider(), &next_version, &context()), base);
        assert_ne!(key(&provider(), &changed_question, &context()), base);
    }

    #[test]
    fn round_trips_through_its_string_form() {
        let base = key(&provider(), &rubric(), &context());

        let parsed = CacheKey::try_from(String::from(base.clone())).expect("key should parse back");

        assert_eq!(parsed, base);
        assert_eq!(base.to_string().len(), 64);
        for text in [
            "",
            "F86E1B3B393C869C4F92172FA9E72EB13809456548A42E643649C6A51AE30EC4",
            "f86e",
        ] {
            assert!(
                CacheKey::try_from(String::from(text)).is_err(),
                "{text:?} should not be a cache key"
            );
        }
    }

    proptest! {
        #[test]
        fn changes_with_any_section_of_the_context(
            name in any::<String>(),
            text in any::<String>(),
            other in any::<String>()
        ) {
            proptest::prop_assume!(text != other);
            let first = Context::new().with_section(name.clone(), text);
            let second = Context::new().with_section(name, other);

            assert_ne!(key(&provider(), &rubric(), &first), key(&provider(), &rubric(), &second));
        }

        #[test]
        fn is_a_lower_case_sha256_for_any_context(
            name in any::<String>(),
            text in any::<String>()
        ) {
            let context = Context::new().with_section(name, text);

            let computed = key(&provider(), &rubric(), &context);

            assert_eq!(CacheKey::try_from(String::from(computed.clone())), Ok(computed));
        }
    }
}
