// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The command line of the `krixis-sandbox-agent` binary.
//!
//! ```text
//! krixis-sandbox-agent [--listen ADDR] [--workspace DIR] [--state-dir DIR]
//!                      [--gitleaks PATH] [--gitleaks-config PATH]
//! krixis-sandbox-agent probe-tcp ADDR [--timeout-ms N]
//! krixis-sandbox-agent --help | --version
//! ```
//!
//! `probe-tcp` exits with 0 when a TCP connection to `ADDR` opens, and with 1 otherwise. A run's
//! Durable Object uses it to check that a container started with `enable_internet(false)` has no
//! direct egress.
//!
//! `--gitleaks` and `--gitleaks-config` name the secret scanner and its configuration. The image
//! of the sandbox sets them, through the defaults: each must belong to root, with its directory,
//! and be writable by no one else ([`crate::scan`]).

use core::time::Duration;
use std::net::SocketAddr;
use std::path::PathBuf;

use crate::server::AgentConfig;

/// The usage text of `--help`.
pub const USAGE: &str = "\
Usage:
  krixis-sandbox-agent [--listen ADDR] [--workspace DIR] [--state-dir DIR]
                       [--gitleaks PATH] [--gitleaks-config PATH]
  krixis-sandbox-agent probe-tcp ADDR [--timeout-ms N]
  krixis-sandbox-agent --help | --version

Options:
  --listen ADDR      Address to listen on [default: 127.0.0.1:8080]
  --workspace DIR    Workspace directory [default: /workspace]
  --state-dir DIR    State directory, outside the workspace [default: /var/lib/krixis-sandbox]
  --gitleaks PATH    Secret scanner, owned by root [default: /usr/local/bin/gitleaks]
  --gitleaks-config PATH
                     Its configuration, owned by root [default: /etc/krixis/gitleaks.toml]
  --timeout-ms N     Timeout of probe-tcp, in milliseconds [default: 3000]
";

/// What the binary was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// Serve the agent. Boxed: the settings are much larger than the other variants.
    Serve(Box<AgentConfig>),
    /// Try to open a TCP connection.
    ProbeTcp {
        /// The address to connect to.
        address: SocketAddr,
        /// How long to try.
        timeout: Duration,
    },
    /// Print the usage.
    Help,
    /// Print the version.
    Version,
}

/// A command line that does not parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CliError {
    /// An option without its value.
    #[error("{0} needs a value")]
    MissingValue(String),
    /// A value that does not parse.
    #[error("invalid value {value:?} for {option}")]
    InvalidValue {
        /// The option.
        option: String,
        /// The value.
        value: String,
    },
    /// An argument the binary does not know.
    #[error("unexpected argument {0:?}")]
    Unexpected(String),
}

/// Parses the arguments, without the program name.
///
/// # Errors
///
/// Returns a [`CliError`] for an unknown argument, a missing value or a value that does not
/// parse.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Invocation, CliError> {
    let mut args = args.into_iter().peekable();
    if args.peek().map(String::as_str) == Some("probe-tcp") {
        args.next();
        return parse_probe(args);
    }
    let mut config = Box::<AgentConfig>::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Invocation::Help),
            "--version" | "-V" => return Ok(Invocation::Version),
            "--listen" => config.listen = parse_value(&arg, args.next())?,
            "--workspace" => config.workspace = PathBuf::from(value(&arg, args.next())?),
            "--state-dir" => config.state_dir = PathBuf::from(value(&arg, args.next())?),
            "--gitleaks" => {
                config.secret_scan.program = PathBuf::from(value(&arg, args.next())?);
            }
            "--gitleaks-config" => {
                config.secret_scan.config = PathBuf::from(value(&arg, args.next())?);
            }
            _ => return Err(CliError::Unexpected(arg)),
        }
    }
    Ok(Invocation::Serve(config))
}

fn parse_probe(args: impl Iterator<Item = String>) -> Result<Invocation, CliError> {
    let mut address = None;
    let mut timeout = Duration::from_secs(3);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--timeout-ms" => timeout = Duration::from_millis(parse_value(&arg, args.next())?),
            _ if address.is_none() && !arg.starts_with('-') => {
                address = Some(parse_value("ADDR", Some(arg))?);
            }
            _ => return Err(CliError::Unexpected(arg)),
        }
    }
    let address = address.ok_or_else(|| CliError::MissingValue("probe-tcp".to_owned()))?;
    Ok(Invocation::ProbeTcp { address, timeout })
}

fn value(option: &str, value: Option<String>) -> Result<String, CliError> {
    value.ok_or_else(|| CliError::MissingValue(option.to_owned()))
}

fn parse_value<T: core::str::FromStr>(option: &str, raw: Option<String>) -> Result<T, CliError> {
    let raw = value(option, raw)?;
    raw.parse().map_err(|_| CliError::InvalidValue {
        option: option.to_owned(),
        value: raw,
    })
}

#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::net::SocketAddr;
    use std::path::PathBuf;

    use similar_asserts::assert_eq;

    use super::{CliError, Invocation, parse};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn no_argument_serves_with_the_defaults() {
        let invocation = parse(args(&[])).expect("should parse");

        assert_eq!(invocation, Invocation::Serve(Box::default()));
    }

    #[test]
    fn options_set_the_config() {
        let invocation = parse(args(&[
            "--listen",
            "0.0.0.0:8080",
            "--workspace",
            "/w",
            "--state-dir",
            "/s",
            "--gitleaks",
            "/opt/gitleaks",
            "--gitleaks-config",
            "/opt/gitleaks.toml",
        ]))
        .expect("should parse");

        let Invocation::Serve(config) = invocation else {
            panic!("should serve: {invocation:?}");
        };
        assert_eq!(config.listen, SocketAddr::from(([0, 0, 0, 0], 8080)));
        assert_eq!(config.workspace, PathBuf::from("/w"));
        assert_eq!(config.state_dir, PathBuf::from("/s"));
        assert_eq!(config.secret_scan.program, PathBuf::from("/opt/gitleaks"));
        assert_eq!(
            config.secret_scan.config,
            PathBuf::from("/opt/gitleaks.toml")
        );
        assert!(
            config.secret_scan.require_root,
            "no option should turn off the check of the scanner files"
        );
    }

    #[test]
    fn probe_tcp_takes_an_address_and_a_timeout() {
        let invocation = parse(args(&["probe-tcp", "1.1.1.1:443", "--timeout-ms", "500"]))
            .expect("should parse");

        assert_eq!(
            invocation,
            Invocation::ProbeTcp {
                address: SocketAddr::from(([1, 1, 1, 1], 443)),
                timeout: Duration::from_millis(500),
            }
        );
    }

    #[test]
    fn refuses_bad_arguments() {
        assert_eq!(
            parse(args(&["--listen"])),
            Err(CliError::MissingValue("--listen".to_owned()))
        );
        assert!(
            matches!(
                parse(args(&["--listen", "nope"])),
                Err(CliError::InvalidValue { .. })
            ),
            "should refuse an invalid address"
        );
        assert_eq!(
            parse(args(&["--bogus"])),
            Err(CliError::Unexpected("--bogus".to_owned()))
        );
        assert_eq!(
            parse(args(&["probe-tcp"])),
            Err(CliError::MissingValue("probe-tcp".to_owned()))
        );
    }
}
