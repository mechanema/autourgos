// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Tests of the paths of section 7, "Final Diff Gate" and "Forbidden Paths": one example per entry
//! of the built-in list, the intent's patterns and the overrides, the fail-closed rules, the table
//! of the specification, and property tests of the normalization and the matching.

mod examples;
mod fail_closed;
mod harness;
mod properties;
mod specification;
