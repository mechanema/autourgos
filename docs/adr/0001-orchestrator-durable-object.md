---
adr: 0001
status: ✅ Accepted
deciders: Nicolas Lamirault
consulted:
informed:
date: 2026-12-02
spdx-license: Apache-2.0
---

# ADR-0001: Host the Orchestrator in a Rust Durable Object

## Context

Autourgos is an agentic software factory written in Rust on the Cloudflare developer platform, inspired by
[strands-factory]. It turns an intent (a GitHub issue, a schedule, a command) into a verified pull request reviewed by a
human. Each intent becomes a *run*: a state machine that moves through phases, calls models and a sandbox, waits for
humans, and can last hours or days.

The draft specification, reviewed in [#25], maps the durable state machine to Cloudflare Workflows, and the per-run lock
and budget to a Durable Object. These facts were checked on 2026-12-02:

- **No Workflows in Rust.** `workers-rs` v0.9.0 (released 2026-11-11) has no Workflows module. A pull request that adds
  Workflows support ([cloudflare/workers-rs#918]) is open and not merged. The feature request
  ([cloudflare/workers-rs#663]) has been open since October 2024.
- **Workflows languages.** Cloudflare documents Workflows for JavaScript and TypeScript (the Workers API) and for Python
  (the Python Workflows SDK). The Workers Rust page does not mention Workflows.
- **Durable Objects in Rust.** `workers-rs` v0.9.0 provides what a Rust orchestrator needs on a Durable Object: the
  `fetch` and `alarm()` handlers, `set_alarm`, `get_alarm` and `delete_alarm`, SQLite storage through `sql()`, and
  `id_from_name` to address an object by name. It also has D1 and Queues bindings, behind the `d1` and `queue` features.
- **Durable Object guarantees.** Each object has a globally unique name, runs single-threaded, and owns strongly
  consistent, transactional storage. Its in-memory state resets when it hibernates, and there is no shutdown hook.
- **Durable Object limits.**
  - An object has one alarm at a time.
  - Alarms run at least once. A failing handler is retried with exponential backoff from 2 seconds, up to 6 times.
  - An alarm handler has a 15-minute wall time limit, and 30 seconds of CPU per invocation by default (up to 5 minutes).
  - Awaiting `fetch()` or other non-storage I/O lets other events interleave. Input gates only protect storage
    operations.
- **What Workflows provide.**
  - `step.do` persists the result of each step.
  - Steps retry with backoff: by default 5 retries, with exponential backoff starting at 10 seconds.
  - `step.sleep` and `step.waitForEvent` pause an instance. An event wait times out after 24 hours by default.
  - A step has no wall time limit, only a CPU limit. A step result is limited to 1 MiB, unless a JavaScript step returns
    a stream.
  - Workflows export metrics per instance and per step, and the Cloudflare dashboard shows them.

Keeping Workflows for the state machine and a Durable Object for the lock and the budget would keep the state of a run in
two places, and the two can disagree after a failure.

## Considered Options

1. **Workflows, as in the draft specification.** A Workflow holds the run state machine. A Durable Object holds the
   per-run lock and budget. With no Rust API, the Workflow and the run logic are written in TypeScript or Python.
2. **Thin TypeScript Workflow over Rust.** A TypeScript `WorkflowEntrypoint` whose steps call the Rust Worker through a
   service binding. The run logic stays in Rust. Workflows provide retries, waits and the dashboard.
3. **One Rust Durable Object per run.** The Durable Object named by the `run_id` is the single source of truth for the
   run. A pure state machine in `autourgos-core` decides each transition. The Durable Object persists the state, executes
   the commands and feeds their results back as events.

## Pros and Cons

### 1. Workflows, as in the draft specification

**Pros:**

- ✅ Step memoization, retries with backoff, sleeps, event waits and an instance dashboard come built in.
- ✅ A step has no wall time limit, so a long step does not need to be split.

**Cons:**

- ❌ The orchestrator is not in Rust. The run logic and the rules of `autourgos-policy` are rewritten in another
  language, or called across a language boundary.
- ❌ The state of a run lives in two places: the Workflow instance and the Durable Object.
- ❌ Two languages, two toolchains and two test suites.
- ❌ The run logic cannot be tested with `cargo test`, and the native local runner ([#23]) cannot reuse it.

### 2. Thin TypeScript Workflow over Rust

**Pros:**

- ✅ Retries, sleeps, event waits and the dashboard come for free.
- ✅ The decisions stay in Rust.

**Cons:**

- ❌ Two languages, two toolchains and two deployments, even if the TypeScript part is small.
- ❌ The run state is split: Workflows own retries, waits and step results, while Rust owns the transitions and the
  budget.
- ❌ The Rust Worker keeps nothing between steps, so the run state travels through step results, limited to 1 MiB
  each.

### 3. One Rust Durable Object per run

**Pros:**

- ✅ One language and one toolchain. Every API it needs exists in `workers-rs` v0.9.0 today.
- ✅ One source of truth per run: phase, counters, budget and diff hashes live in the object's SQLite storage.
- ✅ The `run_id` names the object, so creating the same run twice reaches the same object ([#20]).
- ✅ The pure state machine runs natively under `cargo test` and in the local runner ([#23]), without the Workers
  runtime.
- ✅ It keeps option 2 open: a pure `(state, event) -> (state, commands)` function can later be driven by a Workflow.

**Cons:**

- ❌ We rebuild what Workflows provide: step memoization, retries, timers, event waits and the dashboard.
- ❌ One alarm per object: every timer of a run shares it.
- ❌ An alarm handler stops after 15 minutes of wall time, so long work cannot run inside it.
- ❌ Alarms run at least once and events can be delivered twice, so idempotency is our job.

## Decision

We will write the orchestrator in Rust and host it in one Durable Object per `run_id`, without Cloudflare Workflows.

- The Durable Object is the single source of truth for a run: phase, counters, budget and diff hashes. It also holds
  the per-run lock and meters the budget ([#19]).
- The state machine is a pure function in `autourgos-core`: `(state, event) -> (state, commands)`. It does no I/O and
  reads no clock. The Durable Object passes the current time and new identifiers in as inputs ([#21]).
- Every event, from `fetch` or from `alarm()`, goes through the same loop:
    1. Load the state from SQLite. Drop the event if its id was already applied.
    2. Run the transition.
    3. Write the new state, the event id and the pending commands in one storage transaction, before any external
       call.
    4. Execute the commands. Each command carries an idempotency key.
    5. Feed each result back as a new event.
- Long work does not run inside a handler. The Durable Object starts it, records it as in flight, and resumes when its
  result arrives as an event. How the sandbox reports results is decided in [#6].
- The Durable Object is not a public endpoint. Webhook events reach its `fetch` handler from the queue consumer, after
  the ingress Worker has verified the webhook signature and authorized the sender ([#13], [#20]).

### What the Durable Object Rebuilds from Workflows

| Workflows             | Durable Object                                                        |
| --------------------- | --------------------------------------------------------------------- |
| `step.do` memoization | Persist each step's result before moving on                           |
| Retries with backoff  | `set_alarm` with a computed delay and an attempt counter              |
| `step.waitForEvent`   | Persisted `AwaitingHuman` phase, resumed by a webhook through `fetch` |
| `step.sleep`          | `set_alarm`                                                           |
| Instance dashboard    | D1 run index and OpenTelemetry                                        |

- **Timers.** Every pending deadline (retry backoff, human wait timeout, maximum duration) is a row in a SQLite schedule
  table. The single alarm is always set to the earliest row. The alarm handler processes the due rows and sets the next
  alarm.
- **Alarm failures.** The handler catches its own errors and sets a new alarm, so a run does not stop after the 6
  platform retries.
- **Human waits.** A run that waits for a human is in the `AwaitingHuman` phase (the phase names are fixed in [#19]). A
  webhook resumes it, for example an `issue_comment` event from the intent author or a maintainer ([#13]). To receive
  this event, the GitHub App needs at least read access to the Issues repository permission. A deadline in the schedule
  table closes the run if nobody answers ([#19]).
- **Deduplication.** A redelivered GitHub webhook keeps the same `X-GitHub-Delivery` header, so the delivery id is the
  event id of a webhook event ([#20]).
- **Dashboard.** The Durable Object writes one row per run to a D1 index on every phase change. Workers traces and logs
  are exported over OpenTelemetry. The D1 row is a derived view: if it disagrees with the Durable Object, the Durable
  Object wins.

## Consequences

### Positive

- ✅ Autourgos stays in Rust end to end, on `workers-rs` APIs that exist today.
- ✅ A run has one source of truth. Lock, budget and transitions live in the same object.
- ✅ The state machine is tested natively and reused by the local runner ([#23]).
- ✅ A move to Workflows stays possible: option 2 today, or a Rust Workflows API if [cloudflare/workers-rs#918] lands.

### Negative

- ❌ We own retries, timers, idempotency and the dashboard, and we must test them: retry exhaustion, duplicate events,
  and a shutdown in the middle of a command.
- ❌ The lock is the persisted phase and the in-flight command record, not single-threading. Events can interleave while
  the object awaits `fetch()`, R2 or the sandbox, so each handler checks the persisted state again before it acts.
- ❌ The 15-minute alarm wall time and the CPU limit push all long work out of the handlers and into the sandbox ([#6]).
- ❌ Alarms can fire late: `workers-rs` documents delays of up to a minute during maintenance or failover. Deadlines are
  not precise to the second.
- ❌ Rust tracing spans have the same start and end time unless they include I/O, so spans of pure computation show no
  duration ([#21]).
- ❌ There is no instance dashboard out of the box: the D1 index and its views are ours to build.

### Neutral

- ↔️ Revisit this decision when `workers-rs` ships a Workflows API ([cloudflare/workers-rs#918]).
- ↔️ The D1 run index is a derived view. The Durable Object remains the source of truth.
- ↔️ The specification ([#3]) will describe this design in its architecture and run lifecycle sections, and link this
  ADR.

## References

- Autourgos issues: [#3], [#6], [#13], [#19], [#20], [#21], [#23] and the tracking issue [#25]
- [strands-factory], the project that inspired Autourgos
- `workers-rs`:
  - [Release v0.9.0](https://github.com/cloudflare/workers-rs/releases/tag/v0.9.0)
  - [`durable.rs` at v0.9.0](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/src/durable.rs) and
    [`sql.rs` at v0.9.0](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/src/sql.rs)
  - [`worker` crate features at v0.9.0](https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/Cargo.toml)
  - Workflows support: pull request [cloudflare/workers-rs#918] and issue [cloudflare/workers-rs#663]
- Cloudflare Workers:
  - [Workers in Rust](https://developers.cloudflare.com/workers/languages/rust/) and
    [Rust crates](https://developers.cloudflare.com/workers/languages/rust/crates/)
  - [Workers limits](https://developers.cloudflare.com/workers/platform/limits/)
  - [Service bindings](https://developers.cloudflare.com/workers/runtime-apis/bindings/service-bindings/)
  - [OpenTelemetry export](https://developers.cloudflare.com/observability/export/opentelemetry/)
- Cloudflare Durable Objects:
  - [What are Durable Objects?](https://developers.cloudflare.com/durable-objects/concepts/what-are-durable-objects/)
  - [Alarms](https://developers.cloudflare.com/durable-objects/api/alarms/)
  - [SQLite storage API](https://developers.cloudflare.com/durable-objects/api/sqlite-storage-api/)
  - [Limits](https://developers.cloudflare.com/durable-objects/platform/limits/)
  - [Rules of Durable Objects](https://developers.cloudflare.com/durable-objects/best-practices/rules-of-durable-objects/)
- Cloudflare Workflows:
  - [Workers API](https://developers.cloudflare.com/workflows/build/workers-api/)
  - [Python Workflows SDK](https://developers.cloudflare.com/workflows/python/)
  - [Sleeping and retrying](https://developers.cloudflare.com/workflows/build/sleeping-and-retrying/)
  - [Events and parameters](https://developers.cloudflare.com/workflows/build/events-and-parameters/)
  - [Metrics and analytics](https://developers.cloudflare.com/workflows/observability/metrics-analytics/)
- GitHub:
  - [Best practices for using webhooks](https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks)
  - [Redelivering webhooks](https://docs.github.com/en/webhooks/testing-and-troubleshooting-webhooks/redelivering-webhooks)
  - [Validating webhook deliveries](https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries)
  - [`issue_comment` event](https://docs.github.com/en/webhooks/webhook-events-and-payloads#issue_comment)

[strands-factory]: https://github.com/strands-agents/devtools/tree/main/strands-factory
[cloudflare/workers-rs#918]: https://github.com/cloudflare/workers-rs/pull/918
[cloudflare/workers-rs#663]: https://github.com/cloudflare/workers-rs/issues/663
[#3]: https://github.com/mechanema/autourgos/issues/3
[#6]: https://github.com/mechanema/autourgos/issues/6
[#13]: https://github.com/mechanema/autourgos/issues/13
[#19]: https://github.com/mechanema/autourgos/issues/19
[#20]: https://github.com/mechanema/autourgos/issues/20
[#21]: https://github.com/mechanema/autourgos/issues/21
[#23]: https://github.com/mechanema/autourgos/issues/23
[#25]: https://github.com/mechanema/autourgos/issues/25
