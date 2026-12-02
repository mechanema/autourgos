# How to Check Your Changes Before a Pull Request

## Overview

Use this guide before you open a pull request on Autourgos. It runs on your machine the checks that CI runs on the pull
request: the Git hooks of `.pre-commit-config.yaml` on every kind of file, and format, lint and tests on the Rust code.
Fixing a failure on your machine is faster than waiting for CI to report it.

## Prerequisites

- A clone of Autourgos that builds. See the [tutorial](../tutorials/getting-started.md).
- [prek](https://prek.j178.dev/), 0.5.6 or later. The `minimum_prek_version` field of `.pre-commit-config.yaml` sets
  this version.
- hawkeye, for the license header hook. CI installs hawkeye 7.1.0.
- cargo-audit, for the dependency audit hook. This hook runs only when `Cargo.lock` changes.

## Steps

### 1. Install the Git Hooks

Install the hooks once per clone:

```shell
prek install --prepare-hooks
```

prek installs the `pre-commit` and `commit-msg` hooks, and prepares the environment of each hook. From now on, each
commit runs the checks on the staged files. The `commit-msg` hooks check the `Signed-off-by` trailer and the
[Conventional Commits](https://www.conventionalcommits.org/) format of the message.

### 2. Run the Hooks on Your Files

Run every hook on the files you changed:

```shell
prek run --files <file>...
```

To run them on every file of the repository, as the Prek workflow of CI does, use `make prek`. It runs `prek run -a`.

Some hooks fix the files they check: whitespace, end of file, line endings, license headers, TOML, YAML, Markdown, shell
scripts and Rust format. When one of them changes a file, it fails. Read the change with `git diff`, then run the same
command again until every hook passes.

### 3. Check the Rust Code

Check the format, run Clippy with warnings as errors, run the tests, then check the Wasm crates:

```shell
make lint
make test
make wasm-check
```

`make lint` runs `cargo fmt --all -- --check`, then
`cargo clippy --workspace --all-targets --all-features -- -D warnings`. If the format check fails, run `make fmt` to
format the code, then run `make lint` again.

`make wasm-check` runs `cargo check --target wasm32-unknown-unknown` on the crates that the specification targets at
Wasm. It needs the target: install it once with `rustup target add wasm32-unknown-unknown`.

### 4. Verify It Works

Every command above ends without an error:

- `prek run` shows `Passed` or `Skipped` for each hook. A hook is skipped when none of your files matches it.
- `make lint` prints no diff and no Clippy warning.
- `make test` ends with `test result: ok.` for each test target.
- `make wasm-check` ends with a line that starts with `Finished`.

CI runs these checks on the pull request. The Prek workflow runs every hook on all files, except the three Rust hooks:
`cargo-fmt`, `cargo-clippy` and `cargo-audit`. The Rust CI workflow runs the format check, Clippy, the tests and the
Wasm check.

## Troubleshooting

**Problem**: prek stops before it runs any hook, with an error that a newer version of prek is required.
**Solution**: Update prek to 0.5.6 or later, then run the command again.

**Problem**: The `commit-msg` hook rejects the commit because the `Signed-off-by` trailer is missing.
**Solution**: Commit with `git commit -s`. [CONTRIBUTING](../../CONTRIBUTING.md) explains the sign-off.

**Problem**: The license header hook fails because `hawkeye` is not found.
**Solution**: Install hawkeye. The hook calls the `hawkeye` command from your `PATH`.

## Related

- [CONTRIBUTING](../../CONTRIBUTING.md): how to sign off your work and submit a pull request.
- [Build and run Autourgos](../tutorials/getting-started.md): the Makefile targets used above.
