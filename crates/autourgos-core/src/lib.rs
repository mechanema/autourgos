// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Artifact contracts, identifiers and the pure run state machine of Autourgos.
//!
//! The run state machine is a pure function, `(state, event) -> (state, commands)`. It does no I/O
//! and reads no clock: the run Durable Object passes the time and new identifiers in as inputs.
//!
//! Target: Wasm (`wasm32-unknown-unknown`) and native.
