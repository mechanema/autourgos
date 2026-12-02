// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Ingress Worker of Autourgos.
//!
//! It checks the webhook signature, the kill switch and the sender authorization, then enqueues
//! the intent.
//!
//! Target: Wasm (`wasm32-unknown-unknown`).
