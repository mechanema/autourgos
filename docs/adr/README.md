# Architecture Decision Records

This folder holds the Architecture Decision Records (ADRs) of Autourgos. Each record states one architecture decision:
its context, the options considered with their pros and cons, the decision, its consequences and the sources it relies
on. Records are numbered in order, and their status shows whether a decision is proposed or accepted.

| Number                                        | Title                                                                        | Status      |
| --------------------------------------------- | ---------------------------------------------------------------------------- | ----------- |
| [0001](0001-orchestrator-durable-object.md)   | Host the Orchestrator in a Rust Durable Object                               | ✅ Accepted |
| [0002](0002-agent-loop-in-control-plane.md)   | Run the Agent Loop in the Control Plane and Keep LLM Keys Out of the Sandbox | ✅ Accepted |
| [0003](0003-authorize-triggers-at-ingress.md) | Authorize Triggers at Ingress                                                | ✅ Accepted |
