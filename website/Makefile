# SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
# SPDX-License-Identifier: Apache-2.0

BANNER = K R I X I S  /  W E B S I T E

SHELL = /bin/bash -o pipefail

NO_COLOR=\033[0m
OK_COLOR=\033[32;01m
INFO_COLOR=\033[36m
WHITE_COLOR=\033[1m

INFO=[🔵]

.DEFAULT_GOAL := help

.PHONY: help
help:
	@echo -e "$(OK_COLOR)      $(BANNER)$(NO_COLOR)"
	@echo "------------------------------------------------------------------"
	@echo ""
	@awk 'BEGIN {FS = ":.*##"; printf "Usage: make ${INFO_COLOR}<target>${NO_COLOR}\n"} /^[a-zA-Z_-]+:.*?##/ { printf "  ${INFO_COLOR}%-25s${NO_COLOR} %s\n", $$1, $$2 } /^##@/ { printf "\n${WHITE_COLOR}%s${NO_COLOR}\n", substr($$0, 5) } ' $(MAKEFILE_LIST)
	@echo ""

##@ Development

.PHONY: install
install: ## Install the dependencies pinned in bun.lock
	@echo -e "$(INFO)$(INFO_COLOR)[Install] Installing dependencies$(NO_COLOR)"
	bun install

.PHONY: dev
dev: ## Start the Astro development server on http://localhost:4321
	@echo -e "$(INFO)$(INFO_COLOR)[Dev] Starting Astro development server$(NO_COLOR)"
	bun run dev

.PHONY: build
build: ## Build the static site into dist/
	@echo -e "$(INFO)$(INFO_COLOR)[Build] Building Astro website$(NO_COLOR)"
	bun run build

.PHONY: preview
preview: build ## Build, then serve dist/ locally with wrangler dev, the Cloudflare runtime
	@echo -e "$(INFO)$(INFO_COLOR)[Preview] Serving dist/ with wrangler dev$(NO_COLOR)"
	bunx wrangler dev

##@ Quality

.PHONY: check
check: ## Type-check the site (astro check)
	@echo -e "$(INFO)$(INFO_COLOR)[Check] Running Astro type check$(NO_COLOR)"
	bun run astro check

##@ Maintenance

.PHONY: clean
clean: ## Remove the build output and the local state of Astro and wrangler
	@echo -e "$(INFO)$(INFO_COLOR)[Clean] Removing build artifacts$(NO_COLOR)"
	rm -rf dist/ .astro/ .wrangler/
