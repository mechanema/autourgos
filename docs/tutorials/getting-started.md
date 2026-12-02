# Tutorial: Build and Run Autourgos

## What You'll Learn

- Get the Autourgos source code.
- Build the `autourgos` binary.
- Run the binary and its tests.

## What You'll Build

A local build of the `autourgos` command-line tool, with its tests passing.

Autourgos is at its start. The binary only prints its name and version: the factory that turns an intent into a pull
request is not built yet. This tutorial gets your machine ready for the work that follows.

## Prerequisites

- A Rust toolchain, 1.85 or later, for the 2024 edition.
- Git, Make and Bash. The Makefile runs its recipes with Bash.
- Estimated time: 10 minutes.

## Step 1: Get the Source Code

Clone the repository and enter it:

```shell
git clone https://github.com/mechanema/autourgos.git
cd autourgos
```

Every command of this tutorial runs from this directory.

## Step 2: Build the Binary

Build Autourgos with the Makefile:

```shell
make build
```

The `build` target runs `cargo build --workspace`. Cargo compiles every crate of the workspace and writes the
`autourgos` binary to `target/debug/autourgos`. The build ends with a line that starts with `Finished`.

## Step 3: Run the Binary

Run the binary you just built:

```shell
./target/debug/autourgos
```

You should see its name and version:

```text
autourgos 0.1.0
```

The version comes from `Cargo.toml`, so yours can be newer. The binary reads no argument yet: it prints the same line
whatever you pass to it.

## Step 4: Run the Tests

Run the test suite:

```shell
make test
```

The `test` target runs `cargo test --workspace --all-features`. One test, `prints_name_and_version`, starts the binary
and checks the line it prints. Among the results of the other crates, which have no test yet, the output shows:

```text
running 1 test
test prints_name_and_version ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s
```

The time on the last line changes from one run to the next.

## What You've Accomplished

You built Autourgos from source, ran the binary and saw its tests pass. You have a clone that builds, and a Rust
toolchain that Autourgos accepts.

## Next Steps

- [Check your changes before a pull request](../how-to/check-your-changes.md), to contribute.
- [Command-line interface](../reference/cli.md), for what the command does today and what is planned.
- [Architecture](../explanation/architecture.md), to understand what Autourgos will become.
- The first tutorial that turns an intent into a patch needs the local runner, `autourgos run --local`. It does not
  exist yet. [#23] tracks it.

## Troubleshooting

**Problem**: The build fails because the Rust toolchain is too old.
**Solution**: Check your version with `rustc --version`. Autourgos needs 1.85 or later. If you installed Rust with
rustup, update it with `rustup update stable`.

**Problem**: `make` prints the list of targets and builds nothing.
**Solution**: Run `make` with a target, such as `make build`. With no target, the Makefile prints its help.

[#23]: https://github.com/mechanema/autourgos/issues/23
