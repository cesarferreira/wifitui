.PHONY: all build build-release install install-release bundle sign clean test check fmt lint lint-cross run demo release

LEVEL ?= minor
BIN ?= target/release/wifi

# Default target
all: check build test

# Build debug version
build:
	cargo build

# Build release version
build-release:
	cargo build --release

# Install debug binary to ~/.cargo/bin
install:
	CARGO_INCREMENTAL=0 cargo install --path . --locked --bin wifi --debug --force
	@$(MAKE) --no-print-directory sign BIN=$(HOME)/.cargo/bin/wifi
	@$(MAKE) --no-print-directory bundle

# Install release binary to ~/.cargo/bin
install-release:
	CARGO_INCREMENTAL=0 cargo install --path . --locked --bin wifi --force
	@$(MAKE) --no-print-directory sign BIN=$(HOME)/.cargo/bin/wifi
	@$(MAKE) --no-print-directory bundle

# macOS: build "Wifitui Scanner.app" — the bundle that owns the Location Services
# permission. macOS refuses to attribute a location request to a binary run from a
# terminal, so the scan happens inside this bundle instead; the `wifi` CLI launches
# it and reads the result back. Installed to ~/Library/Application Support/wifitui.
BUNDLE_DIR ?= $(HOME)/Library/Application Support/wifitui
BUNDLE = $(BUNDLE_DIR)/Wifitui Scanner.app

bundle:
	@if [ "$$(uname)" != "Darwin" ]; then echo "bundle: macOS only"; exit 0; fi
	cargo build --release --bin wifitui-scanner
	@rm -rf "$(BUNDLE)"
	@mkdir -p "$(BUNDLE)/Contents/MacOS"
	@cp macos/Scanner-Info.plist "$(BUNDLE)/Contents/Info.plist"
	@cp target/release/wifitui-scanner "$(BUNDLE)/Contents/MacOS/wifitui-scanner"
	@$(MAKE) --no-print-directory sign BIN="$(BUNDLE)" ENTITLEMENTS=macos/Scanner.entitlements
	@echo "built $(BUNDLE)"

# macOS: replace the linker's ad-hoc signature with a real one, so the Info.plist
# embedded by build.rs counts when macOS decides who a location request belongs to.
# A Developer/Development identity is used when one exists: TCC then keys the
# grant to the team and bundle id, so it survives rebuilds. Ad-hoc keys it to the
# binary's hash, which does not.
sign:
	@if [ "$$(uname)" = "Darwin" ] && [ -e "$(BIN)" ]; then \
		ident=$$(security find-identity -v -p codesigning 2>/dev/null | grep -oE '"(Apple Develop(er|ment)[^"]*)"' | head -1 | tr -d '"'); \
		ent=""; [ -n "$(ENTITLEMENTS)" ] && ent="--entitlements $(ENTITLEMENTS)"; \
		if [ -n "$$ident" ]; then \
			codesign --force --options runtime $$ent -s "$$ident" "$(BIN)" && echo "signed $(BIN) as $$ident"; \
		else \
			codesign --force --options runtime $$ent -s - "$(BIN)" && echo "ad-hoc signed $(BIN)"; \
		fi; \
	fi

# Clean build artifacts
clean:
	cargo clean

# Run tests
test:
	cargo test

# Run clippy and check
check:
	cargo check
	cargo clippy --all-targets -- -D warnings

# Format code
fmt:
	cargo fmt

# Lint (check formatting)
lint:
	cargo fmt -- --check
	cargo clippy --all-targets -- -D warnings

# Lint the *other* platform's code, which cfg() hides from a normal build.
# Needs the target's std once: rustup target add x86_64-unknown-linux-gnu
# (checking only — nothing is linked, so no cross-linker is required).
lint-cross:
	cargo clippy --all-targets --target x86_64-unknown-linux-gnu -- -D warnings

# Run with arguments (usage: make run ARGS="--hello")
run:
	cargo run -- $(ARGS)

# Quick demo
demo: install
	@echo "=== wifi demo ==="
	wifi --help

# Bump version, regenerate CHANGELOG.md, tag, publish, and push (requires cargo-release + git-cliff)
release:
	cargo release $(LEVEL) --execute --no-confirm
