// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Tests of the final diff gate of section 7, "Final Diff Gate": one example per rule on patches
//! that git writes as the sandbox agent runs it, checked against `git diff --raw -z`, the
//! fail-closed rules of the parser and of the gate, and property tests of both.

mod examples;
mod fail_closed;
mod harness;
mod properties;
