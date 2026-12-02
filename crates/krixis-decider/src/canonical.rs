// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Canonical JSON, after the JSON Canonicalization Scheme of [RFC 8785].
//!
//! The canonical form has no whitespace, sorts the properties of every object by the UTF-16 code
//! units of their names, and escapes strings as RFC 8785, section 3.2.2.2, says. Numbers are
//! limited to integers that an I-JSON receiver reads exactly, from -(2^53)+1 to (2^53)-1
//! ([RFC 7493], section 2.2): such an integer serializes as its decimal digits, which is what
//! RFC 8785 asks for, with no float formatting to get wrong. Any other number is an error.
//!
//! The order of `serde_json`'s map is not used: it sorts by UTF-8 bytes, or keeps the insertion
//! order when the `preserve_order` feature is on, and both differ from RFC 8785.
//!
//! [RFC 8785]: https://www.rfc-editor.org/rfc/rfc8785
//! [RFC 7493]: https://www.rfc-editor.org/rfc/rfc7493

use alloc::string::{String, ToString as _};
use alloc::vec::Vec;

use serde::Serialize;
use serde_json::{Number, Value};

/// The largest integer that an I-JSON receiver reads exactly: (2^53)-1.
const MAX_EXACT_INTEGER: u64 = (1 << 53) - 1;

/// A value that has no canonical JSON form.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CanonicalJsonError {
    /// The value does not serialize to JSON, for example a map whose keys are not strings.
    #[error("the value does not serialize to JSON")]
    Serialize(#[from] serde_json::Error),
    /// A number that is not an integer from -(2^53)+1 to (2^53)-1.
    #[error("number {0} is not an integer from -(2^53)+1 to (2^53)-1")]
    UnsupportedNumber(String),
}

/// Returns the canonical JSON of `value`.
pub(crate) fn to_canonical_json<T: Serialize + ?Sized>(
    value: &T,
) -> Result<String, CanonicalJsonError> {
    let value = serde_json::to_value(value)?;
    let mut canonical = String::new();
    write_value(&value, &mut canonical)?;
    Ok(canonical)
}

fn write_value(value: &Value, out: &mut String) -> Result<(), CanonicalJsonError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => write_number(number, out)?,
        Value::String(string) => write_string(string, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, out)?;
            }
            out.push(']');
        }
        Value::Object(object) => {
            let mut properties: Vec<(&String, &Value)> = object.iter().collect();
            properties
                .sort_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
            out.push('{');
            for (index, (name, property)) in properties.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(name, out);
                out.push(':');
                write_value(property, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_number(number: &Number, out: &mut String) -> Result<(), CanonicalJsonError> {
    // A float holding a whole value, such as 3.0, is rejected too: `as_i64` and `as_u64` only
    // accept integers.
    let exact = number
        .as_i64()
        .filter(|integer| integer.unsigned_abs() <= MAX_EXACT_INTEGER)
        .map(|integer| integer.to_string());
    match exact {
        Some(digits) => {
            out.push_str(&digits);
            Ok(())
        }
        None => Err(CanonicalJsonError::UnsupportedNumber(number.to_string())),
    }
}

fn write_string(string: &str, out: &mut String) {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

    out.push('"');
    for character in string.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\u{0}'..='\u{1f}' => {
                let code = u32::from(character);
                out.push_str("\\u00");
                out.push(char::from(HEX_DIGITS[(code >> 4) as usize]));
                out.push(char::from(HEX_DIGITS[(code & 0xf) as usize]));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use proptest::prelude::{Just, Strategy, any, prop_oneof, proptest};
    use serde_json::{Map, Value, json};
    use similar_asserts::assert_eq;

    use super::{CanonicalJsonError, MAX_EXACT_INTEGER, to_canonical_json};

    fn canonical(value: &Value) -> String {
        to_canonical_json(value).expect("value should have a canonical form")
    }

    #[test]
    fn has_no_whitespace_and_sorts_properties_recursively() {
        let value = json!({"b": [ {"z": 1, "a": null} ], "a": {"d": true, "c": false}});

        assert_eq!(
            canonical(&value),
            r#"{"a":{"c":false,"d":true},"b":[{"a":null,"z":1}]}"#
        );
    }

    // RFC 8785, section 3.2.3: the sorting test data, where UTF-16 order differs from UTF-8 order.
    #[test]
    fn sorts_properties_by_utf16_code_units() {
        let value: Value = serde_json::from_str(
            r#"{
                "\u20ac": "Euro Sign",
                "\r": "Carriage Return",
                "\ufb33": "Hebrew Letter Dalet With Dagesh",
                "1": "One",
                "\ud83d\ude00": "Emoji: Grinning Face",
                "\u0080": "Control",
                "\u00f6": "Latin Small Letter O With Diaeresis"
            }"#,
        )
        .expect("RFC 8785 test data should parse");

        let canonical = canonical(&value);
        let sorted: Vec<&str> = canonical.split('"').skip(3).step_by(4).collect();

        assert_eq!(
            sorted,
            [
                "Carriage Return",
                "One",
                "Control",
                "Latin Small Letter O With Diaeresis",
                "Euro Sign",
                "Emoji: Grinning Face",
                "Hebrew Letter Dalet With Dagesh",
            ]
        );
    }

    // RFC 8785, section 3.2.2: the string and literals of the sample, without its floats.
    #[test]
    fn serializes_strings_and_literals_as_rfc_8785() {
        let value: Value = serde_json::from_str(concat!(
            r#"{"string": "\u20ac$\u000F\u000aA'\u0042\u0022\u005c\\\"\/", "#,
            r#""literals": [null, true, false]}"#
        ))
        .expect("RFC 8785 sample should parse");

        assert_eq!(
            canonical(&value),
            r#"{"literals":[null,true,false],"string":"€$\u000f\nA'B\"\\\\\"/"}"#
        );
    }

    #[test]
    fn escapes_every_control_character() {
        let value = json!("\u{0}\u{8}\u{9}\u{a}\u{b}\u{c}\u{d}\u{1f}\u{7f}");

        assert_eq!(
            canonical(&value),
            "\"\\u0000\\b\\t\\n\\u000b\\f\\r\\u001f\u{7f}\"",
            "U+007F is outside the control range of RFC 8785 and stays as is"
        );
    }

    #[test]
    fn accepts_integers_that_i_json_reads_exactly() {
        let largest = i64::try_from(MAX_EXACT_INTEGER).expect("2^53 - 1 should fit in i64");

        assert_eq!(
            canonical(&json!([0, -7, largest, -largest])),
            format!("[0,-7,{largest},-{largest}]")
        );
    }

    #[test]
    fn rejects_floats_and_integers_beyond_2_to_the_53() {
        for value in [
            json!(0.5),
            json!(3.0),
            json!(MAX_EXACT_INTEGER + 1),
            json!(-(1_i64 << 53)),
            json!(u64::MAX),
        ] {
            assert!(
                matches!(
                    to_canonical_json(&value),
                    Err(CanonicalJsonError::UnsupportedNumber(_))
                ),
                "{value} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_maps_whose_keys_are_not_strings() {
        let map = BTreeMap::from([((1, 2), "pair")]);

        assert!(
            matches!(
                to_canonical_json(&map),
                Err(CanonicalJsonError::Serialize(_))
            ),
            "a map keyed by tuples should be rejected"
        );
    }

    fn json_values() -> impl Strategy<Value = Value> {
        let exact = i64::try_from(MAX_EXACT_INTEGER).expect("2^53 - 1 should fit in i64");
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            (-exact..=exact).prop_map(Value::from),
            any::<String>().prop_map(Value::String),
        ];
        leaf.prop_recursive(4, 64, 8, |inner| {
            prop_oneof![
                proptest::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
                proptest::collection::btree_map(any::<String>(), inner, 0..8)
                    .prop_map(|map| Value::Object(map.into_iter().collect())),
            ]
        })
    }

    proptest! {
        #[test]
        fn parses_back_to_the_same_value(value in json_values()) {
            let text = canonical(&value);

            let parsed: Value = serde_json::from_str(&text).expect("canonical JSON should parse");

            assert_eq!(parsed, value);
        }

        #[test]
        fn is_a_fixed_point(value in json_values()) {
            let text = canonical(&value);

            let parsed: Value = serde_json::from_str(&text).expect("canonical JSON should parse");

            assert_eq!(canonical(&parsed), text);
        }

        #[test]
        fn does_not_depend_on_the_insertion_order_of_properties(
            properties in proptest::collection::btree_map(any::<String>(), any::<i32>(), 0..16)
        ) {
            let property = |(name, value): (&String, &i32)| (name.clone(), Value::from(*value));
            let forward: Map<String, Value> = properties.iter().map(property).collect();
            let backward: Map<String, Value> = properties.iter().rev().map(property).collect();

            assert_eq!(canonical(&Value::Object(forward)), canonical(&Value::Object(backward)));
        }
    }
}
