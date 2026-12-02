---
adr: 0002
status: ✅ Accepted
deciders: Nicolas Lamirault
consulted:
informed:
date: 2026-12-02
spdx-license: Apache-2.0
---

# ADR-0002: Run the Agent Loop in the Control Plane and Keep LLM Keys Out of the Sandbox

## Context

Autourgos runs three generative agents: the Architect, the Coder and the Critic. Each one runs a tool-use loop: it calls
an LLM, the LLM asks for tools, the tools run, and the results go back to the LLM. This ADR answers two questions from
[#5]: where does that loop run, and which component holds the LLM API keys?

The draft v1.0 specification, reviewed in [#25], contradicts itself. It is not in the repository yet: [#3] bootstraps it.

- Section 2 runs the *coding harness* in the Sandbox.
- Section 7 keeps every API key (Decision Models, LLMs, GitHub) in the control plane, never in the Sandbox.

A harness inside the Sandbox calls an LLM, so it needs a credential there.

The Architect and the Critic only need read-only tools: read files, search, read a diff. The Coder also writes files and
runs commands, such as builds and tests.

Decisions already taken or proposed elsewhere frame the answer:

- One Durable Object per run is the single source of truth for the run: phase, counters, budget ([#4]).
- The Sandbox is a Cloudflare Container. A Rust server inside it, `autourgos-sandbox-agent`, runs commands and file
  operations. The run's Durable Object reaches it through `get_tcp_port`. The container starts with
  `enable_internet(false)` ([#6]).
- The Sandbox holds no git token. It returns a patch, and the control plane commits through the GitHub API ([#7], [#15]).
- Shell commands are checked against an argv allowlist before they run ([#12]), and paths that execute code are denied
  by default ([#11]).

### How strands-factory does it

strands-factory, which inspires Autourgos, splits the work between an agent runtime and a sandbox runtime. Its
architecture page says: "The agent decides; the sandbox executes. Model-generated commands never run where the agent's
credentials are."

- The agent runtime holds model access and the GitHub write token. It has no shell.
- The agent's `shell`, `read`, `write` and `edit` tools call the sandbox runtime with `InvokeAgentRuntimeCommand`.
- The sandbox holds a narrower git credential, and Bedrock access only while `sandbox_bedrock_grants` is on.

Autourgos goes one step further than strands-factory on git: no git token in the Sandbox ([#7]).

### Platform facts, checked on 2026-12-02

Durable Objects:

- CPU time is limited to 30 seconds per invocation by default, and can be raised to 5 minutes with `limits.cpu_ms`.
  Time spent waiting on network requests, storage or other I/O does not count as CPU time.
- An alarm handler has a wall time limit of 15 minutes. An HTTP or RPC invocation has no hard wall time limit while the
  caller stays connected. A Durable Object stays active while a request or other I/O is in flight.
- A Worker on the Paid plan can make 10,000 subrequests per invocation by default, and up to 10 million with
  `limits.subrequests`.
- An isolate has 128 MB of memory. Several Durable Objects of the same class can share one isolate.
- In-memory state is lost on eviction, on a crash and on a code update. By default an active object defers a code update
  for up to 300 seconds.
- Duration is billed in wall-clock time while the object is active and not eligible for hibernation.
- Cloudflare's architecture examples run each agent loop in its own Durable Object. The loop checkpoints after each step
  and uses alarms to continue, one step per alarm, to stay within the 15-minute alarm limit.
- Since Sandbox SDK 1.0, Cloudflare documents running an agent in the same Durable Object as its container, with a tool
  that runs commands in the sandbox.

Containers and the Sandbox:

- Any process in a sandbox can read a token that the sandbox holds. Cloudflare recommends that the token stay in the
  Worker.
- A container started with `enableInternet: false` can only send HTTP and HTTPS requests that an outbound intercept
  handles. An intercept routes requests for a hostname to a `WorkerEntrypoint`, which can add a credential. HTTPS
  interception requires the container to trust a CA certificate at `/etc/cloudflare/certs/cloudflare-containers-ca.crt`.
- The intercept methods (`interceptOutboundHttp`, `interceptOutboundHttps`, `interceptAllOutboundHttp`) exist in the
  JavaScript API of the Durable Object container.

workers-rs v0.9.0 (2026-11-11):

- `Container` exposes `running`, `start`, `wait_for_exit`, `destroy`, `signal` and `get_tcp_port`. Its startup options
  are `entrypoint`, `enable_internet` and `env`.
- We found no outbound intercept API in workers-rs v0.9.0, in `worker` or in `worker-sys`.
- `Env` gives access to Workers Secrets (`secret`) and to Secrets Store (`secret_store`).
- The `DurableObject` trait has an `alarm` handler. `Storage` exposes `set_alarm`, `get_alarm`, `delete_alarm` and SQLite
  storage through `sql`.

AI Gateway:

- AI Gateway can store provider keys (Bring Your Own Keys, kept in Secrets Store), so requests do not carry them.
- AI Gateway tokens are account-scoped. A token with the `Run` permission can send requests through every gateway in the
  account, and use every stored provider key.

### Ruled out from the start

Giving the Sandbox a provider key or an AI Gateway token is not an option. The Sandbox runs commands that the model
writes, and any of them can read the credential. Section 7 of the draft already forbids it.

## Considered Options

1. **Agent loop in the run's Durable Object.** The loop runs in the control plane, in the run's Durable Object ([#4]).
   It calls the LLM itself. Its file and shell tools are calls to `autourgos-sandbox-agent` in the Sandbox. This is the
   strands-factory model.
2. **Harness in the Sandbox behind an LLM proxy.** An existing coding harness runs inside the Sandbox. Its LLM calls go
   to a Worker that adds the real key and charges the run's Durable Object. The Sandbox reaches the Worker in one of two
   ways:
    - with a short-lived token that Autourgos mints for the run, scoped to the run and capped by its budget;
    - through an outbound intercept registered by the run's Durable Object, with no token in the Sandbox at all.
3. **Hybrid, as proposed in [#5].** Option 1 for the Architect and the Critic. Option 1 or option 2 for the Coder, and
   option 2 only behind the proxy.

## Pros and Cons

### 1. Agent loop in the run's Durable Object

**Pros:**

- ✅ No LLM key, AI Gateway token or GitHub token enters the Sandbox. A model-written command cannot read a credential
  that is not there.
- ✅ Every tool call passes through the control plane. The argv allowlist ([#12]), the forbidden paths ([#11]) and the
  audit trail ([#17]) see each call before it runs.
- ✅ The run's Durable Object meters cost where each model call is made. It can refuse the next call when the budget is
  spent.
- ✅ The conversation stays with the rest of the run's state ([#4]). A checkpoint after each step lets the run resume
  after an eviction or a deploy.
- ✅ Model calls need no outbound intercept: the Sandbox keeps `enable_internet(false)`, and `get_tcp_port`, available
  in workers-rs v0.9.0, is enough for tool calls.
- ✅ It follows strands-factory and the agent pattern in the Cloudflare documentation.

**Cons:**

- ❌ Autourgos writes and maintains its own loop in Rust: prompts, tool definitions, retries, context management
  ([#22]). It does not reuse an existing coding harness.
- ❌ Each step must fit in one invocation: 15 minutes of wall time for an alarm, 30 seconds of CPU by default. A long
  build or test run cannot be one blocking call. The sandbox agent ([#6]) must start a command and let the loop poll it.
- ❌ Each tool call is a round trip between the Durable Object and the container.
- ❌ The Durable Object is billed for duration while it waits on model calls.

### 2. Harness in the Sandbox behind an LLM proxy

**Pros:**

- ✅ Reuses an existing coding harness, with its prompts and tools.
- ✅ Tools run next to the files, with no round trip per tool call.
- ✅ The loop does not need to be cut into steps that fit an alarm.
- ✅ Cloudflare documents the intercept pattern for this purpose: the credential stays in the Worker, and the Sandbox
  only reaches the hostnames that the Worker intercepts.

**Cons:**

- ❌ The harness runs its tools inside the Sandbox. The argv allowlist ([#12]), the forbidden paths ([#11]) and the tool
  watchdog never see them, unless the harness is changed to ask the control plane first. The audit trail ([#17]) only
  sees model traffic.
- ❌ The harness and its conversation live where model-written commands run. A command can change the harness or read
  its memory. The conversation is outside the run's single source of truth ([#4]).
- ❌ With `enable_internet(false)` ([#6]), the container can reach a proxy only through an outbound intercept. workers-rs
  v0.9.0 has no intercept API. We have not confirmed that a Rust Worker can export the extra `WorkerEntrypoint` that an
  intercept needs. This may require a TypeScript part or a change in workers-rs.
- ❌ The run token cannot be a Cloudflare token: AI Gateway tokens are account-scoped. Autourgos must mint and check its
  own token, or rely on the intercept to tell which run a request comes from.
- ❌ The proxy must report usage to the run's Durable Object. The budget is enforced in two places.
- ❌ The harness must fit one of two intercept setups. Either it calls the provider's real hostname over HTTPS, and
  must trust the Containers CA certificate. Or it accepts a custom base URL, such as a made-up hostname over plain HTTP
  that only the intercept resolves.

### 3. Hybrid, as proposed in [#5]

**Pros:**

- ✅ The Architect and the Critic get every guarantee of option 1.
- ✅ It leaves room for a reused coding harness where it could help most, in the Coder.

**Cons:**

- ❌ Two loop implementations, two metering paths and two sets of tests.
- ❌ The Coder writes files and runs commands. It is the agent where the gaps of option 2 matter most ([#11], [#12]).
- ❌ The Coder inherits every open implementation question of option 2.

## Decision

Accepted by the maintainer on 2026-12-02.

The decision is **option 1: the agent loop runs in the run's Durable Object, for the Architect, the Coder and the
Critic**. The Sandbox runs tools and holds no credential.

Three facts decide it:

- A harness in the Sandbox runs its own tools there, where the forbidden paths ([#11]) and the argv allowlist ([#12])
  cannot see them.
- Any token in the Sandbox can be read by a model-written command, and AI Gateway tokens cannot be scoped to one run.
- The Rust path to an outbound intercept, which option 2 needs, is not confirmed in workers-rs v0.9.0.

This differs from the proposal in [#5], which left option 2 open for the Coder. The Coder is the agent that writes files
and runs commands, so it is the one that most needs every tool call to pass the control plane checks.

How option 1 works:

- The loop calls the LLM from the run's Durable Object. The key comes from Workers Secrets, Secrets Store or AI Gateway
  stored keys, and never reaches the Sandbox.
- Each step (one model call and the tool calls it asks for) is checkpointed before the next one starts, and continues on
  an alarm.
- Each file or shell tool call goes through the policy checks ([#11], [#12]), then to `autourgos-sandbox-agent` through
  `get_tcp_port`.
- The run's Durable Object counts the usage of each model call and stops the run when the budget is spent.

Option 2 is not adopted now. If an evaluation ([#24]) shows that the Coder needs an existing harness, a later ADR can
reopen option 3, with these conditions:

- the Sandbox holds no key and no token: an outbound intercept adds the key;
- the harness still sends its tool calls through the control plane checks;
- the proxy reports usage to the run's Durable Object.

| Credential                              | Holder                                                                                   | In the Sandbox |
| --------------------------------------- | ---------------------------------------------------------------------------------------- | -------------- |
| LLM provider keys                       | The run's Durable Object, from Workers Secrets or Secrets Store, or stored in AI Gateway | No             |
| AI Gateway token, if AI Gateway is used | The run's Durable Object                                                                 | No             |
| Decision Model keys                     | The control plane ([#8])                                                                 | No             |
| GitHub App key and run tokens           | The control plane ([#7], [#15])                                                          | No             |

**Open questions.** They do not change the decision; the issues named in each one answer them.

1. If option 3 comes back: how a Rust Worker registers an outbound intercept. workers-rs v0.9.0 has no API for it. A
   `wasm-bindgen` binding, a TypeScript part or a change in workers-rs are the candidates. None is checked yet.
2. Which LLM provider, and whether the calls go through AI Gateway or straight to the provider.
3. Where the loop reads the usage of each model call, and how usage converts to budget.
4. How `autourgos-sandbox-agent` runs a long command: start, then poll, so that each step fits in one alarm ([#6]).
5. Where the conversation lives between steps: Durable Object storage, R2, or both ([#22]).
6. Which existing harness, if any, would justify option 3. It must either trust the Containers CA certificate or accept
   a custom base URL.
7. How the Sandbox fetches dependencies for builds and tests while `enable_internet(false)` is on. [#6] lists this as
   open. If it needs an outbound intercept, the Rust gap of question 1 must close for [#6] anyway.

## Consequences

### Positive

- ✅ The Sandbox holds no credential at all: no LLM key, no Decision Model key, no GitHub token.
- ✅ Every tool call passes through the policy checks and the audit trail.
- ✅ The budget is enforced in one place, the run's Durable Object.

### Negative

- ❌ Autourgos owns an agent loop in Rust, and must keep it as good as the existing coding harnesses.
- ❌ The loop is cut into steps that fit an alarm, and the sandbox agent needs asynchronous commands.
- ❌ The run's Durable Object is billed for duration while it waits on model calls.

### Neutral

- ↔️ The specification ([#3]) replaces sections 2 and 7 of the draft. In its new outline, section 4 (LLM access) says
  that the Sandbox runs tools, not the harness. Section 5 (trust boundaries and credentials) lists no credential for the
  Sandbox. Section 13 (open questions) keeps the open questions above until they are answered.
- ↔️ The git side of the same question stays in [#7]: the Sandbox returns a patch, and the control plane commits.
- ↔️ If the loop logic lives in a crate that builds for Wasm and native, the local mode ([#23]) can reuse it.

## References

- Issues: [#3], [#4], [#5], [#6], [#7], [#8], [#11], [#12], [#15], [#17], [#22], [#23], [#24], [#25]
- strands-factory, checked on 2026-12-02 at commit `49a0576`:
  [architecture](https://github.com/strands-agents/devtools/blob/49a05764a8d3e55c4bb29694b454e8b0091f35aa/strands-factory/docs/architecture.md)
  and [security model](https://github.com/strands-agents/devtools/blob/49a05764a8d3e55c4bb29694b454e8b0091f35aa/strands-factory/docs/security.md)
- Durable Objects: [limits](https://developers.cloudflare.com/durable-objects/platform/limits/),
  [pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/),
  [memory and in-memory state](https://developers.cloudflare.com/durable-objects/observability/metrics-and-analytics/),
  [architecture examples](https://developers.cloudflare.com/durable-objects/best-practices/architecture-examples/),
  [storage and code updates](https://developers.cloudflare.com/durable-objects/best-practices/access-durable-objects-storage/)
- Workers: [limits](https://developers.cloudflare.com/workers/platform/limits/) and
  [subrequest limit change](https://developers.cloudflare.com/changelog/post/2026-02-11-subrequests-limit/)
- Containers: [outbound traffic](https://developers.cloudflare.com/containers/configuration/outbound-traffic/) and
  [Durable Object container API](https://developers.cloudflare.com/containers/api/durable-object-container/)
- Sandbox: [credentials and network access](https://developers.cloudflare.com/sandbox/network/),
  [call an authenticated API from a sandbox](https://developers.cloudflare.com/sandbox/network/call-an-authenticated-api/),
  [Sandbox SDK 1.0](https://developers.cloudflare.com/changelog/post/2026-09-30-sandbox-sdk-1-0/) and
  [agent sandbox tool](https://developers.cloudflare.com/agents/tools/sandbox/)
- AI Gateway: [authentication](https://developers.cloudflare.com/ai-gateway/configuration/authentication/) and
  [stored keys](https://developers.cloudflare.com/ai-gateway/configuration/bring-your-own-keys/)
- workers-rs: [v0.9.0 release](https://github.com/cloudflare/workers-rs/releases/tag/v0.9.0),
  [`container.rs`](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/src/container.rs),
  [`worker-sys` container bindings](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker-sys/src/types/durable_object/container.rs),
  [`durable.rs`](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/src/durable.rs) and
  [`env.rs`](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/src/env.rs)

[#3]: https://github.com/mechanema/autourgos/issues/3
[#4]: https://github.com/mechanema/autourgos/issues/4
[#5]: https://github.com/mechanema/autourgos/issues/5
[#6]: https://github.com/mechanema/autourgos/issues/6
[#7]: https://github.com/mechanema/autourgos/issues/7
[#8]: https://github.com/mechanema/autourgos/issues/8
[#11]: https://github.com/mechanema/autourgos/issues/11
[#12]: https://github.com/mechanema/autourgos/issues/12
[#15]: https://github.com/mechanema/autourgos/issues/15
[#17]: https://github.com/mechanema/autourgos/issues/17
[#22]: https://github.com/mechanema/autourgos/issues/22
[#23]: https://github.com/mechanema/autourgos/issues/23
[#24]: https://github.com/mechanema/autourgos/issues/24
[#25]: https://github.com/mechanema/autourgos/issues/25
