# Everyday commands. Run `make help` for the list.
#
# Needs: Rust (via rustup), Node 22, pnpm, and the Tauri system packages for
# your OS (see README.md). On Windows, run these from Git Bash or WSL, or
# copy the commands out of this file.

DESKTOP := apps/desktop

# The macOS certificate `make package` signs with. It is this computer's own
# setting, not the repository's; without one the app is built unsigned.
SIGN_AS = $(or $(APPLE_SIGNING_IDENTITY),$(shell git config --get posta.signingIdentity))

.DEFAULT_GOAL := help

.PHONY: help setup dev dev-app test test-rust test-frontend lint fmt fmt-check clippy typecheck build package clean

help: ## List the available commands
	@grep -E '^[a-zA-Z_-]+:.*## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*## "}; {printf "  %-14s %s\n", $$1, $$2}'

setup: ## Install the desktop frontend's dependencies
	cd $(DESKTOP) && pnpm install --frozen-lockfile

# tauri::generate_context! refuses to compile when apps/desktop/dist is
# missing, so cargo commands that build the desktop crate need it to exist.
$(DESKTOP)/dist:
	mkdir -p $(DESKTOP)/dist

$(DESKTOP)/node_modules:
	cd $(DESKTOP) && pnpm install --frozen-lockfile

dev: $(DESKTOP)/node_modules ## Run the desktop app with live reload
	cd $(DESKTOP) && pnpm tauri dev

dev-app: $(DESKTOP)/node_modules ## Build a debug Posta.app, signed with .dev-signing-identity if present, and open it
	cd $(DESKTOP) && id="$$(head -n 1 ../../.dev-signing-identity 2>/dev/null)"; \
	  if [ -n "$$id" ]; then export APPLE_SIGNING_IDENTITY="$$id"; fi; \
	  pnpm tauri build --debug --bundles app
	open target/debug/bundle/macos/Posta.app

test: test-rust test-frontend ## Run all tests and the frontend type-check

test-rust: $(DESKTOP)/dist ## Run the Rust tests for every crate
	cargo test --workspace

test-frontend: typecheck ## Type-check the frontend (there are no frontend unit tests yet)

lint: fmt-check clippy typecheck ## Check formatting, Rust lints and TypeScript types

fmt: ## Format the Rust code
	cargo fmt --all

fmt-check: ## Fail if the Rust code is not formatted
	cargo fmt --all -- --check

clippy: $(DESKTOP)/dist ## Rust lints, warnings treated as errors (as in CI)
	cargo clippy --workspace --all-targets -- -D warnings

typecheck: $(DESKTOP)/node_modules ## Type-check the frontend
	cd $(DESKTOP) && pnpm exec tsc -b

build: ## Build release binaries of the posta CLI and posta-mcp server
	cargo build --release -p posta-cli -p posta-mcp
	@echo "Built target/release/posta and target/release/posta-mcp"

package: $(DESKTOP)/node_modules ## Build the desktop app installers for this OS, with posta and posta-mcp inside
	node scripts/prepare-sidecars.mjs
	@if [ -n "$(SIGN_AS)" ]; then echo "Signing as $(SIGN_AS)"; else echo "Not signing (see docs/RELEASING.md, \"Signing your own builds\")"; fi
	cd $(DESKTOP) && $(if $(SIGN_AS),APPLE_SIGNING_IDENTITY="$(SIGN_AS)") pnpm tauri build --config ../../scripts/tauri.sidecars.conf.json
	@echo "Installers are in target/release/bundle/"

clean: ## Remove Rust build output and the frontend build
	cargo clean
	rm -rf $(DESKTOP)/dist
