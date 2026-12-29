#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

node tools/house-rules/check.cjs
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
node --test tools/parity/source.test.cjs tools/house-rules/check.test.cjs tools/release/release.test.cjs
