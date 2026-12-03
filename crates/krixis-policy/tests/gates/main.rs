// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Tests of the decision gates of section 7, "Decision Gates": one test per worked example, the
//! fail-closed rules, the stored decision record, and property tests of the aggregation order and
//! the fail-closed rules.

extern crate alloc;

mod examples;
mod fail_closed;
mod harness;
mod properties;
mod record;
