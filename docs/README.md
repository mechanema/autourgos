# Krixis Documentation

Krixis is an agentic software factory in Rust on Cloudflare that turns an intent into a verified pull request. This
documentation follows the [Diátaxis framework](https://diataxis.fr/), which organizes content by what you need right
now.

Krixis requires a Rust toolchain (1.91 or later, which workers-rs 0.9.0 needs) to build it. The factory itself is not built
yet: today the `krixis` binary only prints its name and version. The [specification](specification.md) describes the
target design, and the [roadmap](roadmap.md) orders the work.

## Where to Start

| I want to...                      | Go to                       |
| --------------------------------- | --------------------------- |
| Learn Krixis from scratch         | [Tutorials](tutorials/)     |
| Accomplish a specific task        | [How-to Guides](how-to/)    |
| Look up commands, fields or rules | [Reference](reference/)     |
| Understand how and why it works   | [Explanation](explanation/) |

## Tutorials

Step-by-step lessons for learning Krixis.

- [Build and run Krixis](tutorials/getting-started.md) ← start here

## How-to Guides

Task-oriented guides for specific goals.

- [Check your changes before a pull request](how-to/check-your-changes.md)
- [Set up the GitHub App and the fork](how-to/set-up-github-app-and-fork.md): the deployment checklist of the factory's
  GitHub App, its private key, its forks and the rulesets that require a human approval

## Reference

Complete technical descriptions.

- [Command-line interface](reference/cli.md)
- [Specification](specification.md)

## Explanation

Concepts, architecture, and design decisions.

- [Architecture](explanation/architecture.md)
- [Roadmap](roadmap.md)

## Architecture Decision Records

- [Index of the records](adr/README.md)
- [ADR-0001: Host the Orchestrator in a Rust Durable Object](adr/0001-orchestrator-durable-object.md)
- [ADR-0002: Run the Agent Loop in the Control Plane and Keep LLM Keys Out of the Sandbox](adr/0002-agent-loop-in-control-plane.md)
- [ADR-0003: Authorize Triggers at Ingress](adr/0003-authorize-triggers-at-ingress.md)

---

*Documentation structured with [Diátaxis](https://diataxis.fr/)*
