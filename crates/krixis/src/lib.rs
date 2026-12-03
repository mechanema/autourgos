// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Krixis command-line tool and local runner.
//!
//! The binary is the command-line tool. This library holds the local runner of issue #23,
//! [`local`]: the loop of `krixis-orchestrator`, the one the run's Durable Object drives, on local
//! implementations of its ports, so that a run goes from triage to the patch on one machine,
//! without Cloudflare and without network.
//!
//! Target: native only.

extern crate alloc;

pub mod local;
