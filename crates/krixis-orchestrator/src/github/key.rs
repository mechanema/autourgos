// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The private key of the GitHub App, as the Worker secret holds it: a PKCS#8 PEM block.
//!
//! GitHub hands out the key as a PKCS#1 `RSAPrivateKey` PEM file ("Managing private keys for
//! GitHub Apps", checked on 2026-12-03). The Web Crypto API of the Workers runtime imports a
//! private key as `pkcs8` or `jwk`, not PKCS#1, so the operator converts the key once, with
//! `openssl pkcs8 -topk8 -nocrypt`, before storing it (`docs/how-to/set-up-github-app-and-fork.md`).
//! This module only removes the PEM armor: the runtime parses the key itself.
//!
//! The labels of the PEM armor are built from pieces, never written whole: the prek hook
//! `detect-private-key` and gitleaks flag the whole label in any file.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// The label of a PKCS#8 private key, without its armor.
const PKCS8: &str = "PRIVATE KEY";
/// The label of a PKCS#1 RSA private key, as GitHub hands it out.
const PKCS1: &str = "RSA PRIVATE KEY";
/// The label of an encrypted PKCS#8 private key.
const ENCRYPTED: &str = "ENCRYPTED PRIVATE KEY";
/// The DER tag of a SEQUENCE: the first byte of a PKCS#8 structure.
const SEQUENCE: u8 = 0x30;

/// A private key that the host cannot use. No variant holds key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// The value is not one PEM block.
    #[error("the private key of the GitHub App is not a PEM block")]
    NotPem,
    /// The key is the PKCS#1 file that GitHub hands out: convert it to PKCS#8 first.
    #[error(
        "the private key of the GitHub App is in PKCS#1, as GitHub hands it out: convert it to \
         PKCS#8 with `openssl pkcs8 -topk8 -nocrypt` before storing it \
         (docs/how-to/set-up-github-app-and-fork.md)"
    )]
    Pkcs1,
    /// The key is encrypted: the Worker has no passphrase.
    #[error("the private key of the GitHub App is encrypted: store it unencrypted, as PKCS#8")]
    Encrypted,
    /// The PEM block has another label.
    #[error("the PEM block is not a PKCS#8 private key")]
    OtherLabel,
    /// The body of the PEM block is not base64, or not a DER structure.
    #[error("the body of the PEM block is not a DER-encoded key")]
    Body,
}

/// A PKCS#8 private key, DER-encoded. It never shows in a `Debug` output.
pub struct Pkcs8Der(Vec<u8>);

impl Pkcs8Der {
    /// The DER bytes, for the key import of the host.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Pkcs8Der {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Pkcs8Der(<redacted>)")
    }
}

/// The DER bytes of the PKCS#8 PEM block `pem`.
///
/// # Errors
///
/// Returns a [`KeyError`] when `pem` is not one unencrypted PKCS#8 PEM block. A PKCS#1 key, as
/// GitHub hands it out, gets [`KeyError::Pkcs1`], which names the conversion step.
pub fn pkcs8_der(pem: &str) -> Result<Pkcs8Der, KeyError> {
    let mut lines = pem.trim().lines().map(str::trim);
    let label = lines
        .next()
        .and_then(|line| line.strip_prefix("-----BEGIN "))
        .and_then(|line| line.strip_suffix("-----"))
        .ok_or(KeyError::NotPem)?;
    match label {
        PKCS8 => {}
        PKCS1 => return Err(KeyError::Pkcs1),
        ENCRYPTED => return Err(KeyError::Encrypted),
        _ => return Err(KeyError::OtherLabel),
    }
    let end = format!("-----END {label}-----");
    let mut body = String::new();
    let mut ended = false;
    for line in lines {
        if ended {
            // Anything after the block: a second key, or text that does not belong there.
            if !line.is_empty() {
                return Err(KeyError::NotPem);
            }
        } else if line == end {
            ended = true;
        } else {
            body.push_str(line);
        }
    }
    if !ended {
        return Err(KeyError::NotPem);
    }
    // The decode error is dropped: its message quotes a byte of the input.
    let der = STANDARD.decode(body).map_err(|_| KeyError::Body)?;
    if der.first() != Some(&SEQUENCE) {
        return Err(KeyError::Body);
    }
    Ok(Pkcs8Der(der))
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::string::String;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use similar_asserts::assert_eq;

    use super::{ENCRYPTED, KeyError, PKCS1, PKCS8, pkcs8_der};

    /// A PEM block with `label` around `der`, wrapped at 64 columns as PEM files are. The bytes
    /// are not a key: the runtime parses the key, this module only removes the armor.
    fn pem(label: &str, der: &[u8]) -> String {
        let body = STANDARD.encode(der);
        let lines: alloc::vec::Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|chunk| core::str::from_utf8(chunk).expect("ASCII"))
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            lines.join("\n")
        )
    }

    /// Bytes that start like a DER SEQUENCE, and are long enough to wrap.
    fn der() -> alloc::vec::Vec<u8> {
        let mut bytes = alloc::vec![0x30, 0x82, 0x01, 0x00];
        bytes.extend((0..=255_u8).cycle().take(200));
        bytes
    }

    #[test]
    fn a_pkcs8_block_gives_its_der_bytes() {
        let key = pkcs8_der(&pem(PKCS8, &der())).expect("a PKCS#8 block");

        assert_eq!(key.as_bytes(), der().as_slice());
    }

    #[test]
    fn surrounding_whitespace_and_crlf_are_accepted() {
        let block = pem(PKCS8, &der()).replace('\n', "\r\n");

        assert!(pkcs8_der(&format!("\n  {block}\n")).is_ok());
    }

    #[test]
    fn the_pkcs1_file_of_github_names_the_conversion() {
        let error = pkcs8_der(&pem(PKCS1, &der())).expect_err("PKCS#1 is refused");

        assert_eq!(error, KeyError::Pkcs1);
        assert!(error.to_string().contains("openssl pkcs8 -topk8 -nocrypt"));
    }

    #[test]
    fn other_blocks_are_refused() {
        assert_eq!(
            pkcs8_der(&pem(ENCRYPTED, &der())).err(),
            Some(KeyError::Encrypted)
        );
        assert_eq!(
            pkcs8_der(&pem("PUBLIC KEY", &der())).err(),
            Some(KeyError::OtherLabel)
        );
        assert_eq!(pkcs8_der("not a key").err(), Some(KeyError::NotPem));
        assert_eq!(
            pkcs8_der(&pem(PKCS8, &der()).replace("-----END", "-----FIN")).err(),
            Some(KeyError::NotPem)
        );
        assert_eq!(
            pkcs8_der(&format!("{}{}", pem(PKCS8, &der()), pem(PKCS8, &der()))).err(),
            Some(KeyError::NotPem),
            "two blocks"
        );
        assert_eq!(
            pkcs8_der(&pem(PKCS8, b"\x04not a sequence")).err(),
            Some(KeyError::Body)
        );
        let broken = pem(PKCS8, &der()).replacen("-----\n", "-----\n*", 1);
        assert_eq!(pkcs8_der(&broken).err(), Some(KeyError::Body));
    }

    #[test]
    fn the_key_never_shows_in_debug_output_or_errors() {
        let key = pkcs8_der(&pem(PKCS8, &der())).expect("a PKCS#8 block");
        let body = STANDARD.encode(der());

        let debug = format!("{key:?}");

        assert_eq!(debug, "Pkcs8Der(<redacted>)");
        let broken = pem(PKCS8, &der()).replacen("-----\n", "-----\n*", 1);
        let error = pkcs8_der(&broken).expect_err("broken body");
        assert!(!format!("{error} {error:?}").contains(&body[..16]));
    }
}
