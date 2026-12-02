# Command-Line Interface Reference

## Overview

The `autourgos` command is the command-line tool of Autourgos. Today it only prints its name and version. The commands
of the factory are planned, not implemented: see [Planned Commands](#planned-commands).

## `autourgos`

### Description

Prints the package name and its version on one line, then exits.

### Syntax

```text
autourgos
```

### Parameters

None. The command reads no argument: an argument does not change what it prints.

### Returns

- **Standard output**: one line, `autourgos <version>`. `<version>` is the `version` field of `Cargo.toml`.
- **Exit status**: `0`.

### Errors

None.

### Examples

From a clone, after `make build`:

```shell
./target/debug/autourgos
```

```text
autourgos 0.1.0
```

### See Also

- [Build and run Autourgos](../tutorials/getting-started.md): build the binary and run it.
- [`crates/autourgos/tests/cli.rs`](../../crates/autourgos/tests/cli.rs): the test that checks this output.

---

## Planned Commands

The specification plans two uses of the `autourgos` command. Neither exists yet.

### `autourgos run --local`

**Status**: proposed in [#23], not implemented.

#### Description

Runs one intent through the factory on a local machine, from triage to patch, without Cloudflare. It writes the
artifacts to a local directory. The integration tests run it in CI without network access.

The [Local Mode](../specification.md#local-mode) section of the specification lists what it uses instead of the
Cloudflare services: files instead of R2 and D1, a Docker container or a local process for `autourgos-sandbox-agent`,
the mock decider, and recorded LLM responses.

#### Syntax

As proposed in the specification:

```text
autourgos run --local <intent.json>
```

#### Parameters

- **`<intent.json>`**: a fixture intent. The [`intent.json`](../specification.md#intentjson) section of the
  specification lists its fields.

Other options, the output directory, the output and the exit status are not designed yet. This section will describe
them when [#23] lands.

### Intents from the Command Line

**Status**: open, out of the MVP.

The specification lists a command of the `autourgos` tool as one of the three sources of an intent. How the command
authenticates is open: [ADR-0003] leaves it to an ADR of its own. The [roadmap](../roadmap.md#mvp-scope) keeps this
trigger out of the MVP.

[#23]: https://github.com/mechanema/autourgos/issues/23
[ADR-0003]: ../adr/0003-authorize-triggers-at-ingress.md
