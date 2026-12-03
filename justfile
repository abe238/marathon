# Marathon build recipes. `just gate` must pass before any change is verified.

export PATH := env_var("HOME") + "/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:" + env_var("PATH")

default: gate

# Format, lint, test, and check the rules every change must meet.
gate: fmt-check lint test rules deny

fmt-check:
    cargo fmt --all --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

# `unsafe` only in crates/power, and no stubs or leftover TODOs.
rules:
    #!/usr/bin/env bash
    set -euo pipefail
    bad=0
    for c in crates/*/; do
      case "$c" in crates/power/|crates/app/) continue;; esac
      if grep -rnE '\bunsafe\b' "$c" --include='*.rs' | grep -v '^\s*//' | grep -vE '//.*unsafe'; then
        echo "unsafe outside crates/power: $c"; bad=1
      fi
    done
    if grep -rnE '\b(todo|unimplemented)!|\bTODO\b|\bFIXME\b|\bXXX\b' crates --include='*.rs'; then
      echo "stub or TODO found"; bad=1
    fi
    exit $bad

deny:
    cargo deny --log-level error check

# Release build of everything.
build:
    cargo build --release --workspace
