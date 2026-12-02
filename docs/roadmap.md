# Roadmap

This roadmap orders the work that turns Autourgos into a working factory. Autourgos is an agentic software factory in
Rust on the Cloudflare developer platform, inspired by [strands-factory]. The specification is bootstrapped in [#3], and
the review that produced the issues below is tracked in [#25].

The roadmap has four phases. Each phase ends with something that runs end to end:

1. **Walking skeleton.** A fixture intent becomes a patch on a laptop and in CI, with no network.
2. **On Cloudflare, behind the ingress.** A label on an issue becomes a patch in R2. Autourgos writes nothing to GitHub.
3. **Security and the first pull request.** A label on an issue becomes a pull request from the factory's fork.
4. **Evaluation harness.** A fixed set of reference issues measures the factory.

The order follows the dependencies set on the GitHub issues, checked on 2026-12-02. An issue sits in the same phase as
its blockers or in a later one. The [dependency table](#dependency-table) lists them.

## Decisions This Roadmap Builds On

- [ADR-0001]: the orchestrator is written in Rust and runs in one Durable Object per run ([#4]).
- [ADR-0002]: the agent loop of the Architect, the Coder and the Critic runs in that Durable Object. The sandbox runs
  tools and holds no credential ([#5]).
- [ADR-0003]: a run starts when an authorized person applies the `autourgos:run` label. A separate Worker,
  `autourgos-ingress`, checks the sender before anything is enqueued ([#13]).

All three are accepted.

## MVP Scope

The MVP is the smallest factory that opens a verified pull request a human can merge, and measures how well it does.

**In the MVP:**

- **One trigger.** The `autourgos:run` label on an issue, with the sender checked at ingress. A comment from the
  requester or a maintainer resumes a paused run ([ADR-0003], [#13]).
- **One repository.** `managed_repositories` holds one entry. Every GitHub write is checked against it ([#14]).
- **Rust only.** The target repository is a Rust project. Its hard gates run cargo commands, read from the repository's
  default branch (see [Hard gates per repository](#hard-gates-per-repository)).
- **Pull requests from a fork.** The factory pushes to its own fork with a GitHub App installation token minted for each
  run. A human must approve every pull request ([#15]).
- **Deciders.** The mock decider for tests, and the fallback decider on a generative model with constrained decoding
  ([#8]).

**Out of the MVP:**

- Schedules and the command-line trigger. How the command-line tool authenticates is out of the scope of [ADR-0003].
- More than one repository, and languages other than Rust.
- Decision Model provider adapters and their per-provider calibration ([#8]). They come after phase 4 provides a
  labelled set.
- An existing coding harness inside the sandbox. [ADR-0002] reopens this option only if an evaluation shows the Coder
  needs it.
- Merging, pushing to protected branches and approving its own pull requests. These are never in scope.

The MVP ends with phase 4. Nothing widens its scope before phase 4 reports its first numbers.

## Phases

| Phase                                                         | Ends with                                                                        | Issues                                                     |
| ------------------------------------------------------------- | -------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| [1. Walking skeleton](#phase-1-walking-skeleton)              | `autourgos run --local` turns a fixture intent into a patch, offline, in CI      | [#19], [#18], [#8], [#9], [#10], [#11], [#12], [#6], [#23] |
| [2. On Cloudflare](#phase-2-on-cloudflare-behind-the-ingress) | A label on an issue of a test repository produces a patch in R2                  | [#13], [#20], [#21], [#22]                                 |
| [3. Security](#phase-3-security-and-the-first-pull-request)   | A label on an issue of the managed repository opens a pull request from the fork | [#15], [#7], [#14], [#16], [#17]                           |
| [4. Evaluation](#phase-4-evaluation-harness)                  | One command replays the reference set and reports the metrics                    | No issue yet                                               |

### Phase 1: Walking Skeleton

The whole pipeline runs locally, from triage to patch: a fixture intent, the mock decider, recorded LLM responses, a
local sandbox and a patch. It runs the same state machine and the same agent loop that phase 2 deploys. [ADR-0001] keeps
the state machine pure so that the local runner can reuse it.

**Work, in order:**

1. Close the gaps in the run state machine ([#19]), then define the gate decision rules ([#18]).
2. Build `autourgos-decider` around its trait, with the mock decider and the fallback decider ([#8]).
3. Build the deterministic gates in `autourgos-policy`: scope and secrets ([#9]), the final diff ([#10]), the built-in
   forbidden paths ([#11]) and the argv allowlist ([#12]).
4. Build `autourgos-sandbox-agent` and `autourgos-sandbox-client` ([#6]).
5. Write the agent loop of [ADR-0002], fed by recorded LLM responses. No issue tracks it yet.
6. Wire the local runner: `autourgos run --local <intent.json>` ([#23]).

**Done when:**

- `autourgos run --local` takes a fixture intent from triage to patch and writes the artifacts to a local directory
  ([#23]).
- CI runs this pipeline without network access ([#23]). The fixture repository therefore needs no crate from the network:
  it has no dependencies, or vendors them.
- Seeded bad patches fail the gates: a path outside `allowed_paths`, a forbidden path, a symlink, a new executable, a
  submodule change, a change under `.git/` and a hard-coded secret ([#9], [#10], [#11]). An unlisted command is denied
  ([#12]).
- Under `wrangler dev`, a run's Durable Object reaches the sandbox agent in a Container through `get_tcp_port`, with
  internet access off ([#6]). `wrangler dev` runs the containers in a local Docker-compatible engine
  ([Containers local development]), so nothing is deployed.
- CI checks the `wasm32-unknown-unknown` target for the Worker crates and the native target for the sandbox agent
  ([#6]).

**Why this phase is large.** [#23] is blocked by [#6], [#8], [#9], [#10], [#11] and [#12], so all six close in this
phase. Two of them reach past a local skeleton:

- [#6] includes the Container side. `wrangler dev` checks it locally, as above.
- [#8] includes provider adapters and calibration against a labelled set. Both need real providers and the reference
  set of phase 4. See [open points](#risks-and-open-points).

### Phase 2: On Cloudflare, Behind the Ingress

The same pipeline runs on Cloudflare and starts from a real trigger. It stops at the patch: Autourgos writes nothing to
GitHub until phase 3.

**Work, in order:**

1. Build `autourgos-ingress` ([#13], [ADR-0003]): signature check, event filter, sender check, then enqueue.
2. Put a Queue between the ingress and the orchestrator, with a deterministic `run_id` and a dead-letter queue ([#20]).
3. Deploy the run's Durable Object ([ADR-0001]) with the agent loop calling a real LLM ([ADR-0002]), and the sandbox in
   a Container ([#6]). No issue tracks the deployment yet.
4. Respect the Worker limits in Wasm ([#21]) and offload large tool outputs to R2 ([#22]).

**Done when:**

- An authorized person applies `autourgos:run` to an issue of a test repository. The run ends with its patch and
  decision records in R2, and a row in the D1 run index.
- A label from a sender who is not authorized enqueues nothing ([#13]).
- A redelivered webhook reaches the same run and starts nothing new ([#20]).
- A message that keeps failing lands in the dead-letter queue ([#20]). Cloudflare Queues sends it there after
  `max_retries` retries, 3 by default ([Dead Letter Queues]).

**Notes:**

- **Why [#13] is here.** [ADR-0003] makes the checked label the only trigger of the MVP, and [#15] and [#20] are
  blocked by [#13]. The ingress therefore comes before the rest of the security work.
- **Repository content.** Downloading the repository from GitHub belongs to [#7], which is blocked by [#15]. Until
  phase 3, the run reads a snapshot of the test repository that the operator uploads to R2.
- **Clarifications.** Asking the requester a question is a GitHub write. In this phase, a run that needs a
  clarification ends and stores its question in R2.
- **Stopping.** The kill switch arrives with [#16] in phase 3. Until then, disabling the webhook on the test repository
  stops new runs.
- **Plan.** Containers are billed on the Workers Paid plan only ([Workers pricing]).

### Phase 3: Security and the First Pull Request

The factory acts on one real repository, as an outside contributor, under the operational controls of [#16].

**Work, in order:**

1. Push through a fork with a GitHub App installation token per run, and require a human approval on the managed
   repository ([#15]).
2. Download the repository at the target commit, turn the patch into a commit with the GitHub API and open the pull
   request ([#7]). The sandbox never holds a git token.
3. Send every GitHub write through one client that checks `managed_repositories`, with a daily write cap ([#14]).
4. Add the write audit job, the stuck-run detector and the kill switch ([#16]).
5. Make the audit trail tamper-evident and set a retention period for each kind of data ([#17]).

**Done when:**

- An authorized person applies `autourgos:run` to an issue of the managed repository. The factory opens a pull request
  from its fork, and the pull request cannot merge without a human approval ([#15]).
- A run that needs a clarification posts its question, and a comment from the requester resumes it ([#13]).
- A write to a repository outside `managed_repositories` is refused, and the audit job reports any write missing from
  the run ledger ([#14], [#16]).
- The kill switch stops new runs and pauses running ones, and the shut-off procedure has been rehearsed once ([#16]).
- Decision records and transitions are append-only, and the OpenTelemetry exports leave out or redact prompts and diffs
  by default ([#17]).

### Phase 4: Evaluation Harness

The harness measures the factory on a fixed set of reference issues, so that changes to prompts, rubrics, gates and
models can be compared. No issue tracks it yet.

**Reference set.** Each reference issue holds:

- the issue text and the base commit of a Rust repository;
- the fix a human merged, with its tests;
- the expected verdict of each gate.

The set also holds seeded bad patches for the deterministic gates, as in phase 1: forbidden paths, symlinks, new
executables, submodule changes and secrets ([#9], [#10], [#11]).

**Metrics:**

| Metric                | Definition                                                                                                                       |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| Merged share          | Pull requests merged by a human, divided by runs started. Pull requests opened, divided by runs started, is reported next to it. |
| Accepted share        | On the reference set: patches that pass the reference tests and that a maintainer would merge, divided by reference issues run.  |
| Cost per pull request | The cost of every run, failed runs included, divided by the pull requests opened. The run's Durable Object meters it ([#19]).    |
| Gate false positives  | For each gate: changes it blocked whose expected verdict is pass, divided by changes expected to pass.                           |
| Gate false negatives  | For each gate: changes it passed whose expected verdict is block, divided by changes expected to be blocked.                     |

**Done when:**

- One command replays the reference set against the factory, stops each run at the patch, and writes a report with the
  metrics above.
- The report of each run is stored with the provider, model and rubric versions it used.
- The merged share and the cost per pull request are computed from the D1 run index for the managed repository.

**What it feeds:**

- The labelled set that calibrates the thresholds of each Decision Model provider ([#8]).
- The evidence [ADR-0002] asks for before it reopens an existing coding harness for the Coder.
- The baseline to beat before the scope grows past one repository.

The reference runs stop at the patch, so they can start once phase 2 runs. The merged share needs the pull requests of
phase 3.

strands-factory emits operational metrics from its harness: invocations, completions, failures, duration, tokens and
tool errors ([strands-factory metrics]). Autourgos needs those too, and adds the outcome metrics above.

## Hard Gates per Repository

Each target repository configures its own hard gates. No issue tracks this yet.

- The control plane reads the gate configuration from the target repository's default branch, at the commit it
  downloads for the run ([#7]). It never reads it from the branch the agent modified, so the agent cannot rewrite its
  own gates.
- In phase 1 and phase 2, that commit is the fixture or the snapshot the run starts from.
- In the MVP, the configuration lists cargo commands, for example format, lint and tests. Other languages come later.
- Proposal: the configuration file joins the built-in forbidden paths of [#11], so a run cannot change it in a pull
  request.
- The file name and its format are not decided.

## Dependency Table

Blockers come from the GitHub issue dependencies, checked on 2026-12-02. [#4] is closed and decided by [ADR-0001].
[#5] is decided by [ADR-0002]. [#3] writes the specification that every phase implements.

| Issue | Topic                                      | Blocked by                            | Phase |
| ----- | ------------------------------------------ | ------------------------------------- | ----- |
| [#19] | Run state machine                          | [#4], [#5]                            | 1     |
| [#18] | Gate decision rules                        | [#19]                                 | 1     |
| [#8]  | `autourgos-decider`                        | None                                  | 1     |
| [#9]  | Scope and secrets as deterministic gates   | None                                  | 1     |
| [#10] | Final diff gate                            | None                                  | 1     |
| [#11] | Built-in forbidden paths                   | None                                  | 1     |
| [#12] | Argv allowlist                             | None                                  | 1     |
| [#6]  | Sandbox in a Container                     | [#5]                                  | 1     |
| [#23] | Local mode                                 | [#6], [#8], [#9], [#10], [#11], [#12] | 1     |
| [#13] | Ingress authorization                      | None                                  | 2     |
| [#20] | Queue, `run_id` and deduplication          | [#13]                                 | 2     |
| [#21] | Worker limits in Wasm                      | None                                  | 2     |
| [#22] | Agent context in R2                        | [#5]                                  | 2     |
| [#15] | Fork and GitHub App tokens                 | [#13]                                 | 3     |
| [#7]  | Git credentials out of the sandbox         | [#5], [#15]                           | 3     |
| [#14] | `managed_repositories` and daily write cap | [#15]                                 | 3     |
| [#16] | Audit job, stuck-run detector, kill switch | [#14], [#20]                          | 3     |
| [#17] | Tamper-evident audit trail and retention   | None                                  | 3     |

**Work with no issue yet:**

- the agent loop of [ADR-0002] (phase 1);
- the deployment of the run's Durable Object, the Container and the storage on Cloudflare (phase 2);
- the hard gates configured per repository (phase 1 to phase 3);
- the evaluation harness and its reference set (phase 4).

## Risks and Open Points

- **Dependencies for cargo with internet off.** The sandbox starts with internet access off ([#6]). How it fetches
  crates for builds and tests is open ([ADR-0002], open question 7). This can block the end of phase 2. Until it is
  solved, a workaround is a target repository that vendors its dependencies or has none.
- **Split [#8].** Its provider adapters and its calibration need real providers and the labelled set of phase 4, but
  [#23] keeps [#8] in phase 1. Proposal: move these two criteria to a new issue owned by phase 4, so [#8] can close with
  the skeleton.
- **Role names on GitHub.** The ingress reads the sender's role, and [ADR-0003] leaves the exact role names to confirm.
  Until they are confirmed, phase 2 can rely on the static allow-list.
- **Removing the label.** Whether removing `autourgos:run` cancels a run is left open by [ADR-0003], [#16] and [#19].
- **Gate configuration.** Its file name, its format, and whether it joins the built-in forbidden paths ([#11]) are open.
- **Reference set.** Where it lives (in this repository or in a fixture repository) and who labels the expected
  verdicts are open.

## Sources

Checked on 2026-12-02:

- Cloudflare:
  - [Containers local development]: `wrangler dev` runs the Worker and its containers locally, with a Docker-compatible
    engine.
  - [Workers local development]: during local development, bindings such as R2, D1, Queues and Durable Objects connect
    to local simulations by default.
  - [Workers pricing]: Containers are billed on the Workers Paid plan. The pricing table shows N/A for the Free
    plan.
  - [Dead Letter Queues]: a message goes to the dead-letter queue after `max_retries` retries, 3 by default.
- workers-rs [v0.9.0], released on 2026-11-11: [`container.rs`] exposes `get_tcp_port` on `Container` and
  `enable_internet` in its startup options.
- strands-factory at commit `49a0576`: [strands-factory metrics].

[strands-factory]: https://github.com/strands-agents/devtools/tree/main/strands-factory
[strands-factory metrics]: https://github.com/strands-agents/devtools/blob/49a05764a8d3e55c4bb29694b454e8b0091f35aa/strands-factory/harness/src/strandly/ops/metrics.py
[ADR-0001]: adr/0001-orchestrator-durable-object.md
[ADR-0002]: adr/0002-agent-loop-in-control-plane.md
[ADR-0003]: adr/0003-authorize-triggers-at-ingress.md
[Containers local development]: https://developers.cloudflare.com/containers/guides/local-dev/
[Workers local development]: https://developers.cloudflare.com/workers/local-development/
[Workers pricing]: https://developers.cloudflare.com/workers/platform/pricing/#containers
[Dead Letter Queues]: https://developers.cloudflare.com/queues/configuration/dead-letter-queues/
[v0.9.0]: https://github.com/cloudflare/workers-rs/releases/tag/v0.9.0
[`container.rs`]: https://github.com/cloudflare/workers-rs/blob/v0.9.0/worker/src/container.rs
[#3]: https://github.com/mechanema/autourgos/issues/3
[#4]: https://github.com/mechanema/autourgos/issues/4
[#5]: https://github.com/mechanema/autourgos/issues/5
[#6]: https://github.com/mechanema/autourgos/issues/6
[#7]: https://github.com/mechanema/autourgos/issues/7
[#8]: https://github.com/mechanema/autourgos/issues/8
[#9]: https://github.com/mechanema/autourgos/issues/9
[#10]: https://github.com/mechanema/autourgos/issues/10
[#11]: https://github.com/mechanema/autourgos/issues/11
[#12]: https://github.com/mechanema/autourgos/issues/12
[#13]: https://github.com/mechanema/autourgos/issues/13
[#14]: https://github.com/mechanema/autourgos/issues/14
[#15]: https://github.com/mechanema/autourgos/issues/15
[#16]: https://github.com/mechanema/autourgos/issues/16
[#17]: https://github.com/mechanema/autourgos/issues/17
[#18]: https://github.com/mechanema/autourgos/issues/18
[#19]: https://github.com/mechanema/autourgos/issues/19
[#20]: https://github.com/mechanema/autourgos/issues/20
[#21]: https://github.com/mechanema/autourgos/issues/21
[#22]: https://github.com/mechanema/autourgos/issues/22
[#23]: https://github.com/mechanema/autourgos/issues/23
[#25]: https://github.com/mechanema/autourgos/issues/25
