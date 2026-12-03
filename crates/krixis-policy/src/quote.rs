// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The C-style quoting of path names in Git's output, as `quote.c` of Git v2.47.3 writes and reads
//! it, with `core.quotePath` at its default value, true.

use alloc::vec::Vec;

/// Whether Git quotes `byte` in a path name: `cq_must_quote` of `quote.c`.
///
/// Git quotes the control characters, `"`, `\`, DEL and every byte above 0x7F. A space is not
/// quoted.
const fn must_quote(byte: u8) -> bool {
    byte < 0x20 || byte == b'"' || byte == b'\\' || byte >= 0x7f
}

/// The letter that escapes `byte`, or `None` when Git writes it in octal: `cq_lookup` of
/// `quote.c`.
const fn escape_letter(byte: u8) -> Option<u8> {
    match byte {
        0x07 => Some(b'a'),
        0x08 => Some(b'b'),
        b'\t' => Some(b't'),
        b'\n' => Some(b'n'),
        0x0b => Some(b'v'),
        0x0c => Some(b'f'),
        b'\r' => Some(b'r'),
        b'"' => Some(b'"'),
        b'\\' => Some(b'\\'),
        _ => None,
    }
}

/// The byte that the letter of an escape stands for: `unquote_c_style` of `quote.c`.
const fn escaped_byte(letter: u8) -> Option<u8> {
    match letter {
        b'a' => Some(0x07),
        b'b' => Some(0x08),
        b't' => Some(b'\t'),
        b'n' => Some(b'\n'),
        b'v' => Some(0x0b),
        b'f' => Some(0x0c),
        b'r' => Some(b'\r'),
        b'"' => Some(b'"'),
        b'\\' => Some(b'\\'),
        _ => None,
    }
}

/// Writes `prefix` then `name` to `out` as Git does: `quote_two_c_style` of `quote.c`.
///
/// When no byte needs quoting, both go out as they are. Otherwise both go out between double
/// quotes, and each byte that needs it is escaped with a letter, such as `\t`, or in three octal
/// digits, such as `\303`.
pub(crate) fn quote_two(out: &mut Vec<u8>, prefix: &[u8], name: &[u8]) {
    if !prefix.iter().chain(name).any(|byte| must_quote(*byte)) {
        out.extend_from_slice(prefix);
        out.extend_from_slice(name);
        return;
    }
    out.push(b'"');
    for &byte in prefix.iter().chain(name) {
        if !must_quote(byte) {
            out.push(byte);
            continue;
        }
        out.push(b'\\');
        match escape_letter(byte) {
            Some(letter) => out.push(letter),
            None => out.extend_from_slice(&[
                b'0' + (byte >> 6),
                b'0' + ((byte >> 3) & 0o7),
                b'0' + (byte & 0o7),
            ]),
        }
    }
    out.push(b'"');
}

/// Reads the quoted name at the start of `input`: `unquote_c_style` of `quote.c`.
///
/// Returns the name and the bytes after its closing quote. Returns `None` when `input` does not
/// start with `"`, holds an escape that Git does not read, or has no closing quote. An octal escape
/// has three digits, and the first one is at most 3.
pub(crate) fn unquote(input: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut rest = input.strip_prefix(b"\"")?;
    let mut name = Vec::new();
    loop {
        let (&byte, after) = rest.split_first()?;
        rest = after;
        match byte {
            b'"' => return Some((name, rest)),
            b'\\' => {
                let (&letter, after) = rest.split_first()?;
                rest = after;
                if let Some(escaped) = escaped_byte(letter) {
                    name.push(escaped);
                    continue;
                }
                let [middle, low, after @ ..] = rest else {
                    return None;
                };
                if !matches!(letter, b'0'..=b'3') || !is_octal(*middle) || !is_octal(*low) {
                    return None;
                }
                name.push(((letter - b'0') << 6) | ((middle - b'0') << 3) | (low - b'0'));
                rest = after;
            }
            other => name.push(other),
        }
    }
}

/// Whether `byte` is an octal digit.
const fn is_octal(byte: u8) -> bool {
    matches!(byte, b'0'..=b'7')
}

#[cfg(test)]
mod tests {
    use similar_asserts::assert_eq;

    use super::{quote_two, unquote};

    fn quoted(prefix: &str, name: &[u8]) -> String {
        let mut out = Vec::new();
        quote_two(&mut out, prefix.as_bytes(), name);
        String::from_utf8(out).expect("the quoted name should be ASCII")
    }

    #[test]
    fn leaves_a_space_bare() {
        assert_eq!(quoted("a/", b"my file.rs"), "a/my file.rs");
    }

    #[test]
    fn quotes_the_prefix_with_the_name() {
        assert_eq!(quoted("a/", b"x\ty"), r#""a/x\ty""#);
        assert_eq!(quoted("b/", "café".as_bytes()), r#""b/caf\303\251""#);
        assert_eq!(quoted("", b"q\"b\\s\x01\x7f"), r#""q\"b\\s\001\177""#);
    }

    #[test]
    fn unquotes_what_it_quotes() {
        let name = b"\x07\x08\t\n\x0b\x0c\r\"\\\x01\x7f\xff x";
        let quoted = quoted("a/", name);
        let (unquoted, rest) = unquote(quoted.as_bytes()).expect("should unquote");
        assert_eq!(unquoted, [b"a/".as_slice(), name].concat());
        assert!(rest.is_empty(), "nothing should follow the closing quote");
    }

    #[test]
    fn rejects_what_git_does_not_read() {
        for input in [
            r#"a/x"#,
            r#""a/x"#,
            r#""a/\q""#,
            r#""a/\400""#,
            r#""a/\08""#,
            r#""a/\3""#,
        ] {
            assert_eq!(unquote(input.as_bytes()), None, "input {input:?}");
        }
    }
}
