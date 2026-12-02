# SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
# SPDX-License-Identifier: Apache-2.0

# The image of the sandbox Container: krixis-sandbox-agent, Git for the diff, and tini as
# process 1, so that SIGTERM reaches the agent and orphaned processes are reaped.
#
# The build context is the root of the repository, as crates/krixis-worker/wrangler.jsonc sets it.
# Cloudflare Containers run linux/amd64 images:
#
#   docker build --platform linux/amd64 -f crates/krixis-sandbox-agent/Dockerfile .
#
# The image holds no credential. The ENTRYPOINT must match AGENT_ENTRYPOINT in
# crates/krixis-sandbox-client/src/container.rs: a test checks it.

FROM docker.io/library/rust:1.99.1-slim-trixie@sha256:f6c4a35d21dbb3c89d7a8d056c193e94fc09037f2b58dd858b09c39a47dd02d7 AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked --package krixis-sandbox-agent --bin krixis-sandbox-agent

FROM docker.io/library/debian:trixie-20261123-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

RUN apt-get update \
  && apt-get install --yes --no-install-recommends git tini \
  && rm -rf /var/lib/apt/lists/*

# An unprivileged user owns the workspace and the state directory of the agent.
RUN useradd --uid 10001 --user-group --create-home --home-dir /home/sandbox --shell /usr/sbin/nologin sandbox \
  && install --directory --owner sandbox --group sandbox /workspace /var/lib/krixis-sandbox

COPY --from=build /src/target/release/krixis-sandbox-agent /usr/local/bin/krixis-sandbox-agent

USER sandbox
WORKDIR /workspace
ENV HOME=/home/sandbox

# wrangler dev reaches only the ports that the image exposes.
EXPOSE 8080

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/krixis-sandbox-agent", "--listen", "0.0.0.0:8080", "--workspace", "/workspace", "--state-dir", "/var/lib/krixis-sandbox"]
