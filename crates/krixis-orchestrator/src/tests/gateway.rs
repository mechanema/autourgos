// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Error 2044 of AI Gateway, through the loop.

use core::cell::RefCell;

use krixis_agent::gateway::AiGateway;
use krixis_core::run::{EscalationReason, Phase};
use serde_json::json;
use similar_asserts::assert_eq;

use super::harness::{Harness, confident_decider, config};
use crate::gateway::{GatewayClient, GatewayToken, Http, HttpError, HttpReply};

/// AI Gateway with no Anthropic key stored: every request gets error 2044.
#[derive(Debug, Default)]
struct NoStoredKey {
    headers: RefCell<Vec<Vec<(String, String)>>>,
}

impl Http for &NoStoredKey {
    async fn post(
        &self,
        _url: &str,
        headers: &[(&str, &str)],
        _body: Vec<u8>,
    ) -> Result<HttpReply, HttpError> {
        self.headers.borrow_mut().push(
            headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        );
        Ok(HttpReply {
            status: 400,
            body: json!({
                "success": false,
                "errors": [{
                    "code": 2044,
                    "message": "Customer-provided provider credentials are required for this request"
                }]
            })
            .to_string()
            .into_bytes(),
        })
    }
}

#[test]
fn error_2044_fails_the_model_call_and_never_falls_back() {
    // Arrange
    let gateway = NoStoredKey::default();
    let client = GatewayClient::new(
        &gateway,
        &AiGateway {
            account_id: "account".to_owned(),
            gateway_id: "krixis".to_owned(),
        },
        &GatewayToken::new("test-gateway-token".to_owned()),
        600_000,
    );
    let harness = Harness::new(client, confident_decider());
    harness.start(config());

    // Act
    let reports = harness.run_to_rest();

    // Assert: one request per attempt, then the retries run out.
    let requests = gateway.headers.borrow();
    assert_eq!(requests.len(), 3, "one call and two retries, nothing else");
    for headers in requests.iter() {
        assert!(
            headers
                .iter()
                .all(|(name, _)| name != "x-api-key" && name != "authorization"),
            "no request should carry a provider key: {headers:?}"
        );
        assert!(
            headers.contains(&("cf-aig-no-wholesale".to_owned(), "true".to_owned())),
            "every request should block the fallback to Unified Billing"
        );
    }
    let failures: Vec<_> = reports
        .iter()
        .flat_map(|report| report.failures.iter())
        .collect();
    assert_eq!(failures.len(), 3);
    assert!(
        failures
            .iter()
            .all(|failure| failure.message.contains("2044")),
        "{failures:?}"
    );
    assert_eq!(
        harness
            .snapshot()
            .run
            .as_ref()
            .map(krixis_core::run::Run::phase),
        Some(Phase::Escalated(EscalationReason::CommandRetries))
    );
}
