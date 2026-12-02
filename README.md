# Krixis

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://github.com/mechanema/autourgos/blob/main/LICENSE)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/mechanema/autourgos/badge)](https://scorecard.dev/viewer/?uri=github.com/mechanema/autourgos)

An agentic software factory in Rust on Cloudflare that turns an intent into a verified pull request.

See the [documentation](docs/README.md) for the tutorials, guides, reference, explanations and design decisions.

## Features

TODO

## Development

Krixis is a Rust binary. It needs a stable Rust toolchain (1.91 or later, which workers-rs 0.9.0 needs) and
[prek](https://prek.j178.dev/) for the Git hooks.

```bash
prek install --prepare-hooks  # install the pre-commit and commit-msg Git hooks
make build                    # build the binary
make test                     # run the tests
make lint                     # check formatting and run clippy
make run                      # run the binary (pass arguments with ARGS="...")
```

## Contributing

Contributions are welcome! Please feel free to submit a Pull Request.
See [CONTRIBUTING](CONTRIBUTING.md)

## License

See [LICENSE](LICENSE)
