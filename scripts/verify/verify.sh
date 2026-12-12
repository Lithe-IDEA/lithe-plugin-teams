#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${LITHE_CORE_RUST_DIR:?Set LITHE_CORE_RUST_DIR to the matching Core checkout}"
: "${LITHE_IDE_DIR:?Set LITHE_IDE_DIR to the matching desktop checkout}"
scripts/build/prepare-sdk.sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
scripts/build/package.sh release
scripts/verify/workbench.sh
python3 scripts/verify/walkthrough.py
