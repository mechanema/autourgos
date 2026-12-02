// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Queue consumer and run Durable Object of Krixis.
//!
//! The run Durable Object is not a public endpoint: events reach it from the queue consumer. The
//! `fetch` handler serves one development route, and only when the `KRIXIS_DEV_ROUTES` variable
//! is `enabled`, as in the local `wrangler.jsonc`:
//!
//! ```text
//! POST /dev/runs/<run_id>/sandbox/smoke
//! ```
//!
//! It runs the fixed smoke probes of the sandbox in the run Durable Object named `<run_id>`.
//! Every other request gets a 404.
//!
//! Target: Wasm (`wasm32-unknown-unknown`).

mod run;

use worker::{Context, Env, Method, Request, Response, Result, event};

/// The binding of the run Durable Object namespace.
const RUN_BINDING: &str = "RUN";
/// The variable that turns the development routes on.
const DEV_ROUTES_VAR: &str = "KRIXIS_DEV_ROUTES";

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let dev_routes = env
        .var(DEV_ROUTES_VAR)
        .is_ok_and(|value| value.to_string() == "enabled");
    if !dev_routes || req.method() != Method::Post {
        return Response::error("Not Found", 404);
    }
    let path = req.path();
    let Some(run_id) = smoke_run_id(&path) else {
        return Response::error("Not Found", 404);
    };
    let stub = env
        .durable_object(RUN_BINDING)?
        .id_from_name(run_id)?
        .get_stub()?;
    let url = format!("https://run{}", run::SMOKE_PATH);
    stub.fetch_with_request(Request::new(&url, Method::Post)?)
        .await
}

/// The run id of `/dev/runs/<run_id>/sandbox/smoke`: 1 to 64 ASCII letters, digits, `-` or `_`.
fn smoke_run_id(path: &str) -> Option<&str> {
    let run_id = path
        .strip_prefix("/dev/runs/")?
        .strip_suffix("/sandbox/smoke")?;
    let valid = !run_id.is_empty()
        && run_id.len() <= 64
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    valid.then_some(run_id)
}

#[cfg(test)]
mod tests {
    use super::smoke_run_id;

    #[test]
    fn smoke_route_takes_a_plain_run_id() {
        assert_eq!(smoke_run_id("/dev/runs/run-1/sandbox/smoke"), Some("run-1"));
        for path in [
            "/dev/runs//sandbox/smoke",
            "/dev/runs/a/b/sandbox/smoke",
            "/dev/runs/../sandbox/smoke",
            "/runs/run-1/sandbox/smoke",
            "/dev/runs/run-1/sandbox/exec",
        ] {
            assert_eq!(smoke_run_id(path), None, "should refuse {path}");
        }
    }
}
