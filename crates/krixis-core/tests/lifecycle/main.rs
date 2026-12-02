// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Tests of the run state machine of section 6, "Run Lifecycle": one test per transition of the
//! state diagram, and property tests over random event sequences.

mod harness;
mod properties;
mod transitions;
