// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The HTTP port of the GitHub client: one request, as the host sends it.

use alloc::vec::Vec;

use crate::gateway::{HttpError, HttpReply};

/// The HTTP methods of the GitHub client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `PATCH`.
    Patch,
    /// `DELETE`.
    Delete,
}

/// One HTTP request to the GitHub API, as the host sends it: `worker::Fetch` in the Worker.
#[expect(
    async_fn_in_trait,
    reason = "no Send bound on purpose: the futures of worker::Fetch are not Send, and both hosts \
              await on one thread"
)]
pub trait GitHubHttp {
    /// Sends one request and reads the whole reply.
    ///
    /// The headers hold a credential: the host never logs them, and never puts them in an error.
    ///
    /// # Errors
    ///
    /// Returns an [`HttpError`] when no reply came. An HTTP error status is a reply.
    async fn send(
        &self,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<HttpReply, HttpError>;
}
