#!/usr/bin/env bash
# Each measurement owns a clean process, a fresh preferences directory, and a matching project.
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ "$(uname -s)" == Darwin ]] || { echo 'This sampler uses macOS ps.' >&2; exit 2; }
if [[ "${1:-}" != --compiled ]]; then
  scripts/build/package.sh release
  scripts/verify/workbench.sh --compile "$PWD/.artifacts/workbench.test"
fi
export LITHE_PLUGIN_CONTRACT_DIR="$LITHE_CORE_RUST_DIR/shared/plugins/contract/v1"
export LITHE_CORE_FIXTURE_DIR="$LITHE_CORE_RUST_DIR/rust/fixtures"
python3 scripts/verify/profile.py
