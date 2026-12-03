// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Tests of the command allowlist of section 7, "Command Allowlist": one example per rule and per
//! denied argument, the examples of issue #12, the commands that reach GitHub, the table of the
//! specification, the review verdict and the tool watchdog, and property tests of the matching.

mod examples;
mod properties;
mod specification;
mod watchdog;
