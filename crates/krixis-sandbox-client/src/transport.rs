// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The HTTP exchange with the agent, behind a trait.
//!
//! In a Worker, [`crate::container::ContainerTransport`] sends the request to the container port
//! of the run's Durable Object. Tests and the local mode use other transports.

use core::future::Future;

/// The HTTP methods of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `DELETE`.
    Delete,
}

/// A request to the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// The method.
    pub method: Method,
    /// The path and the query, such as `/v1/jobs/j1?wait_ms=1000`.
    pub path: String,
    /// A JSON body.
    pub body: Option<Vec<u8>>,
}

/// An answer of the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// The HTTP status.
    pub status: u16,
    /// The body.
    pub body: Vec<u8>,
}

/// The agent could not be reached: the container is not ready, stopped or crashed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct TransportError(pub String);

/// Sends a request to the agent.
///
/// The futures are not `Send`: the Workers runtime runs one thread per isolate.
pub trait Transport {
    /// Sends one request and reads the whole answer.
    fn send(
        &self,
        request: HttpRequest,
    ) -> impl Future<Output = Result<HttpResponse, TransportError>>;
}
