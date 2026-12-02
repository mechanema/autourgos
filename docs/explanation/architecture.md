# Architecture

## Overview

Autourgos turns an intent into a pull request that passed every gate. A human reviews the pull request and decides
whether to merge it. Autourgos is written in Rust and runs on the Cloudflare developer platform.

This page explains how the parts of Autourgos fit together, and why. It describes the target design: none of it is
built yet. The [specification](../specification.md) gives the details, and the [roadmap](../roadmap.md) orders the work.
Each decision below links the Architecture Decision Record (ADR) that took it. A point that only an open issue proposes
is marked as proposed.

## Background

An intent is a request to change one repository. In the MVP, it comes from one source: a GitHub issue that an authorized
person labels `autourgos/run`. The specification also lists schedules and a command of the `autourgos` tool, but the
[roadmap](../roadmap.md#mvp-scope) keeps them out of the MVP.

Autourgos feeds text it does not control to generative models: issue bodies, comments, repository content and tool
output. The specification treats every input as untrusted: it is data, never instructions. A model can still be swayed
by injected text, so the design keeps credentials and the power to write out of the models' reach. Most of the
architecture follows from this.

## Core Concepts

### Run

Each intent becomes a run: one attempt to turn the intent into a pull request. A run moves through states, from triage
to planning, coding, gates and publishing. It can wait days for a human to answer a question. One Durable Object holds
the state of each run ([ADR-0001]).

### Control Plane and Sandbox

The control plane is the set of Workers and Durable Objects of Autourgos. It holds every credential. The sandbox is a
Cloudflare Container, one per run, that runs builds, tests and file operations. It holds no credential ([ADR-0002]).

### Agents

Three agents do the creative work. The Architect writes the plan, the Coder writes the code, and the Critic reviews it.
Each agent is a generative model in a tool-use loop ([ADR-0002]).

### Gates

Gates check the work between the agents. A hard gate is a deterministic check with a pass or fail result: format, lint,
tests, secret scan and the final diff. A decision gate asks a Decision Model the closed questions of a rubric, and turns
the answers into a verdict (proposed in [#18]). Hard gates run first, and decision gates only see what the hard gates
let through (proposed in [#9]).

## How It Works

The [Architecture](../specification.md#4-architecture) section of the specification draws the components. A run goes
through them in this order:

1. GitHub sends a webhook to `autourgos-ingress`, a Worker of its own. The ingress checks the signature, the kill
   switch, the event, the repository and the sender. Then it puts the intent on a queue and answers GitHub at once
   ([ADR-0003]).
2. A queue consumer in `autourgos-worker` delivers the intent to the run's Durable Object. The `run_id` names that
   object, so a webhook delivered twice reaches the same run ([ADR-0001], proposed in [#20]).
3. The Durable Object runs the state machine. The state machine is a pure function in `autourgos-core`: it takes the
   state and an event, and returns the new state and a list of commands. The Durable Object stores the result, then
   runs the commands: a model call, a sandbox call, a write to GitHub. Each result comes back as a new event
   ([ADR-0001]).
4. The agents run their tool-use loop in the Durable Object. Each file or shell tool call passes the policy checks, then
   goes to `autourgos-sandbox-agent` in the sandbox ([ADR-0002]).
5. The patch goes through the gates. The control plane stores it in R2, commits it to the factory's fork with the
   GitHub API, and opens a pull request from the fork (proposed in [#7] and [#15]).

Think of the Durable Object as the foreman of the run. It keeps the only record of what happened, hands each task to
the right place, and holds the keys the run needs. The sandbox is the workshop: it does the work it is given, with no
key to any door.

## Design Decisions

### Why One Durable Object per Run?

[ADR-0001] hosts the orchestrator in one Rust Durable Object per run, without Cloudflare Workflows. The ADR found no
Workflows API in `workers-rs` v0.9.0, the library that runs Rust on Workers, while every Durable Object API the
orchestrator needs exists there. Autourgos stays in one language and one toolchain.

A run also gets one source of truth: its phase, counters, budget and diff hashes live in the same object. The state
machine is pure, so it runs under `cargo test` and in the local runner ([#23]) without the Workers runtime.

### Why Does the Agent Loop Run in the Control Plane?

[ADR-0002] runs the loop of all three agents in the run's Durable Object, and keeps the sandbox free of credentials.
Three facts decide it:

- A coding harness inside the sandbox runs its own tools there, where the forbidden paths ([#11]) and the command
  allowlist ([#12]) cannot see them.
- A command written by a model can read any token in the sandbox.
- The Rust path to an outbound intercept, which a key-free sandbox harness needs, is not confirmed.

With the loop in the control plane, every tool call passes the policy checks, and the budget is enforced in one place.

### Why Is the Ingress a Worker of Its Own?

Under [ADR-0003], a GitHub issue starts a run only when an authorized person applies the `autourgos/run` label, and the
ingress checks that person before anything is enqueued. A Durable Object's `env`
holds the bindings of the Worker that defines it. An ingress inside the orchestrator Worker would give the run code the
webhook secret and the allow-lists. As a Worker of its own, only the ingress binds them. The agents run in a Worker
that has none of these bindings, so they can neither read nor change who is allowed.

### Alternatives Considered

- **Cloudflare Workflows** for the state machine, either for the whole run or as a thin TypeScript layer over Rust
  ([ADR-0001]). Both split the run state in two places and add a second language and toolchain.
- **An existing coding harness in the sandbox**, behind a proxy that adds the LLM key, or a hybrid where only the Coder
  may run there ([ADR-0002]). The harness would run its tools out of sight of the policy checks. A later ADR can reopen
  this option only if an evaluation shows the Coder needs it.
- **Other trigger rules** ([ADR-0003]): trust GitHub roles alone, a comment command with allow-lists, or authorization
  in the run's Durable Object. Trusting roles alone lets any token that can apply labels start a run, the factory's own
  App included. A comment command makes the ingress parse free text from anyone. Authorization in the Durable Object
  lets unauthorized events wake the orchestrator, and puts the lists within reach of the code that runs agent tools.

## Tradeoffs

### Advantages

- Autourgos stays in Rust end to end ([ADR-0001]).
- Each run has one source of truth, which also holds its lock and its budget ([ADR-0001]).
- The sandbox holds no credential at all: no LLM key, no Decision Model key, no GitHub token ([ADR-0002]).
- Every tool call passes the policy checks and the audit trail ([ADR-0002]).
- Strangers, bots and the factory itself cannot start or resume a run ([ADR-0003]).

### Disadvantages

- Autourgos builds what Workflows would give it: retries, timers, idempotency and a run dashboard ([ADR-0001]).
- Each agent step must fit in one alarm of the Durable Object, so long sandbox commands run outside the handler
  ([ADR-0001], [ADR-0002]).
- Autourgos owns an agent loop in Rust, and must keep it as good as the existing coding harnesses ([ADR-0002]).
- The ingress is a second Worker to build and deploy, and each trigger costs one GitHub API call. When GitHub fails, new
  runs are denied ([ADR-0003]).

The design trades build effort for control. Autourgos writes what a platform or an existing harness would give it, so
that every credential and every tool call stays in the control plane.

## Common Misconceptions

### Autourgos Merges Its Own Pull Requests

**Wrong**: Autourgos merges a pull request once every gate passes.
**Correct**: Autourgos never merges a pull request, never pushes to a protected branch and never approves its own pull
requests. A human reviews each pull request and decides whether to merge it. See the non-goals of the
[specification](../specification.md#non-goals).

### The Agents Run in the Sandbox

**Wrong**: The agents run inside the sandbox, with an LLM key.
**Correct**: The agents run in the run's Durable Object. The sandbox runs the tools they ask for, and holds no
credential ([ADR-0002]).

### Anyone Who Can Label an Issue Starts a Run

**Wrong**: Any account that can apply the `autourgos/run` label starts a run.
**Correct**: GitHub limits who can apply labels, and the ingress checks the sender again: the static allow-list, or a
Triage, Write, Maintain or Admin role on the repository. Bots pass only through the allow-list, and the factory's own
account never passes ([ADR-0003]).

## Real-World Examples

Autourgos has not run yet, so there is no real run to show. The roadmap defines the first end-to-end runs, one per
phase:

- Phase 1: a fixture intent becomes a patch on a laptop and in CI, with no network ([#23]).
- Phase 2: a label on an issue of a test repository becomes a patch in R2. Autourgos writes nothing to GitHub.
- Phase 3: a label on an issue of the managed repository becomes a pull request from the factory's fork.

## Related Concepts

- [Roadmap](../roadmap.md): the phases, the MVP scope and how the factory will be measured.
- [Specification](../specification.md): the run lifecycle, the gates, the artifact contracts and the trust boundaries.
- [Architecture Decision Records](../adr/README.md): the full context, options and consequences of each decision.

## Further Reading

- [Cloudflare Durable Objects](https://developers.cloudflare.com/durable-objects/)
- [Cloudflare Containers](https://developers.cloudflare.com/containers/)
- [`workers-rs`](https://github.com/cloudflare/workers-rs), to write Cloudflare Workers in Rust through WebAssembly.

[#7]: https://github.com/mechanema/autourgos/issues/7
[#9]: https://github.com/mechanema/autourgos/issues/9
[#11]: https://github.com/mechanema/autourgos/issues/11
[#12]: https://github.com/mechanema/autourgos/issues/12
[#15]: https://github.com/mechanema/autourgos/issues/15
[#18]: https://github.com/mechanema/autourgos/issues/18
[#20]: https://github.com/mechanema/autourgos/issues/20
[#23]: https://github.com/mechanema/autourgos/issues/23
[ADR-0001]: ../adr/0001-orchestrator-durable-object.md
[ADR-0002]: ../adr/0002-agent-loop-in-control-plane.md
[ADR-0003]: ../adr/0003-authorize-triggers-at-ingress.md
