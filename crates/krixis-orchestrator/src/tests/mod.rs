// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The loop, run natively: in-memory storage, recorded model replies, the mock decider and a fake
//! sandbox.
//!
//! The tests live in the crate, not in `tests/`: they replace the final diff gate, which fails every
//! patch until issue #10, through a field that only test builds have.

mod crash;
mod events;
mod gateway;
mod github;
mod harness;
mod run;
mod tools;
