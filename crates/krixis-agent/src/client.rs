// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The model client: how a request reaches the model.
//!
//! `krixis-agent` holds no HTTP client. The Worker implements [`ModelClient`] over its fetch, to
//! Cloudflare AI Gateway (see [`gateway`](crate::gateway)), and the tests and the local runner use
//! [`ReplayClient`].

use core::cell::RefCell;
use core::error::Error;

use crate::messages::{MessagesRequest, MessagesResponse};

/// Sends one Messages API request and returns the reply.
///
/// Another provider needs only another implementation, which maps its own API to these types.
///
/// The future has no `Send` bound: the Workers runtime runs one thread per isolate, and the futures
/// of its fetch are not `Send`.
#[expect(
    async_fn_in_trait,
    reason = "no Send bound on purpose: the futures of worker::Fetch are not Send, and both callers \
              (the Durable Object and the local runner) await on one thread"
)]
pub trait ModelClient {
    /// Why a call failed: the model could not be reached, or answered with an HTTP error.
    type Error: Error;

    /// Sends `request` and returns the reply.
    ///
    /// # Errors
    ///
    /// Returns [`Self::Error`] when the call failed. A reply that
    /// [`Conversation::apply_reply`](crate::Conversation::apply_reply) refuses is not an error
    /// here.
    async fn send(&self, request: &MessagesRequest) -> Result<MessagesResponse, Self::Error>;
}

/// A client that replays recorded Messages API responses, in order, without network access.
///
/// It keeps the requests it receives, so that a test can check what was sent. The local runner
/// (issue #23) reads the recorded responses from files and hands their text to
/// [`from_json`](Self::from_json).
#[derive(Debug)]
pub struct ReplayClient {
    responses: Vec<MessagesResponse>,
    requests: RefCell<Vec<MessagesRequest>>,
}

impl ReplayClient {
    /// A client that answers with `responses`, in order.
    #[must_use]
    pub const fn new(responses: Vec<MessagesResponse>) -> Self {
        Self {
            responses,
            requests: RefCell::new(Vec::new()),
        }
    }

    /// A client that answers with the responses of `json`: a JSON array of Messages API responses.
    ///
    /// # Errors
    ///
    /// Returns a [`serde_json::Error`] when `json` is not an array of Messages API responses.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json).map(Self::new)
    }

    /// The requests received so far, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<MessagesRequest> {
        self.requests.borrow().clone()
    }

    /// How many responses are left.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.responses
            .len()
            .saturating_sub(self.requests.borrow().len())
    }
}

impl ModelClient for ReplayClient {
    type Error = ReplayError;

    async fn send(&self, request: &MessagesRequest) -> Result<MessagesResponse, Self::Error> {
        let mut requests = self.requests.borrow_mut();
        let served = requests.len();
        let response = self
            .responses
            .get(served)
            .cloned()
            .ok_or(ReplayError::Exhausted { served })?;
        requests.push(request.clone());
        Ok(response)
    }
}

/// A [`ReplayClient`] call that has no response.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    /// Every recorded response was served.
    #[error("the {served} recorded responses are all served")]
    Exhausted {
        /// How many responses were served.
        served: usize,
    },
}

#[cfg(test)]
mod tests {
    use core::pin::pin;
    use core::task::{Context, Poll, Waker};

    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::{ModelClient as _, ReplayClient, ReplayError};
    use crate::messages::{MessagesRequest, MessagesResponse};

    fn request(model: &str) -> MessagesRequest {
        MessagesRequest {
            model: model.to_owned(),
            max_tokens: 16,
            system: String::new(),
            tools: Vec::new(),
            messages: Vec::new(),
            output_config: None,
        }
    }

    /// Polls `future` once: the replay client answers at once.
    fn ready<F: Future>(future: F) -> F::Output {
        let mut context = Context::from_waker(Waker::noop());
        match pin!(future).poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("the replay client should answer at once"),
        }
    }

    #[test]
    fn it_answers_in_order_then_runs_out() {
        let client = ReplayClient::from_json(
            &json!([
                {"id": "msg_1", "model": "m", "content": [], "stop_reason": "end_turn"},
                {"id": "msg_2", "model": "m", "content": [], "stop_reason": "end_turn"}
            ])
            .to_string(),
        )
        .expect("should read the recorded responses");

        let first: MessagesResponse =
            ready(client.send(&request("a"))).expect("should answer the first request");
        let second = ready(client.send(&request("b"))).expect("should answer the second request");
        let third = ready(client.send(&request("c")));

        assert_eq!(first.id, "msg_1");
        assert_eq!(second.id, "msg_2");
        assert_eq!(third, Err(ReplayError::Exhausted { served: 2 }));
        assert_eq!(client.remaining(), 0);
        assert_eq!(client.requests(), vec![request("a"), request("b")]);
    }
}
