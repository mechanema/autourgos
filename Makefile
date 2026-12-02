# SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
# SPDX-License-Identifier: Apache-2.0

BANNER = A U T O U R G O S

SHELL = /bin/bash -o pipefail

DIR = $(shell pwd)

# Colors for terminal output
NO_COLOR=\033[0m
OK_COLOR=\033[32;01m
ERROR_COLOR=\033[31;01m
WARN_COLOR=\033[33;01m
INFO_COLOR=\033[36m
WHITE_COLOR=\033[1m
MAKE_COLOR=\033[33;01m%-20s\033[0m

.DEFAULT_GOAL := help

# Define common messages
# OK=[✅]
# KO=[🔴]
# WARN=[⚠️]
# INFO=[🔵]
OK=[🟢]
KO=[🔴]
WARN=[🟠]
INFO=[🔵]


.PHONY: help
help:
	@echo -e "$(OK_COLOR)      $(BANNER)$(NO_COLOR)"
	@echo "------------------------------------------------------------------"
	@echo ""
	@awk 'BEGIN {FS = ":.*##"; printf "Usage: make ${INFO_COLOR}<target>${NO_COLOR}\n"} /^[a-zA-Z_-]+:.*?##/ { printf "  ${INFO_COLOR}%-25s${NO_COLOR} %s\n", $$1, $$2 } /^##@/ { printf "\n${WHITE_COLOR}%s${NO_COLOR}\n", substr($$0, 5) } ' $(MAKEFILE_LIST)
	@echo ""

guard-%:
	@if [ "${${*}}" = "" ]; then \
		echo -e "$(ERROR_COLOR)Environment variable $* not set$(NO_COLOR)"; \
		exit 1; \
	fi

check-%:
	@if $$(hash $* 2> /dev/null); then \
		echo -e "$(OK_COLOR)$(OK)$(NO_COLOR) $*"; \
	else \
		echo -e "$(ERROR_COLOR)$(KO)$(NO_COLOR) $*"; \
	fi

.PHONY: clean
clean: ## Clean project
	@echo -e "$(INFO)$(INFO_COLOR)[Clean] Processing $(NO_COLOR)"
	@cargo clean

##@ Development

.PHONY: build
build: ## Build the project
	@echo -e "$(INFO)$(INFO_COLOR)[Build] Processing $(NO_COLOR)"
	@cargo build

.PHONY: test
test: ## Run the tests
	@echo -e "$(INFO)$(INFO_COLOR)[Test] Processing $(NO_COLOR)"
	@cargo test

.PHONY: lint
lint: ## Check formatting and run clippy (warnings as errors)
	@echo -e "$(INFO)$(INFO_COLOR)[Lint] Processing $(NO_COLOR)"
	@cargo fmt --all -- --check
	@cargo clippy --all-targets --all-features -- -D warnings

.PHONY: fmt
fmt: ## Format the code
	@echo -e "$(INFO)$(INFO_COLOR)[Fmt] Processing $(NO_COLOR)"
	@cargo fmt --all

.PHONY: run
run: ## Run the binary (pass arguments with ARGS="...")
	@echo -e "$(INFO)$(INFO_COLOR)[Run] Processing $(NO_COLOR)"
	@cargo run -- $(ARGS)

##@ Quality

.PHONY: prek
prek: ## Run the prek hooks on all files
	@echo -e "$(INFO)$(INFO_COLOR)[Prek] Running prek hooks $(NO_COLOR)"
	@prek run -a
