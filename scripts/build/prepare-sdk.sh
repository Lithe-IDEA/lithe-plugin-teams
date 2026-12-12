#!/usr/bin/env bash
# Use the exact local SDK for this unreleased protocol extension, without vendoring it.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${LITHE_CORE_RUST_DIR:?Set LITHE_CORE_RUST_DIR to the matching Lithe-core-rust checkout}"
sdk="$(cd "$LITHE_CORE_RUST_DIR/shared/plugins/sdk/rust" && pwd -P)"
export LC_ALL=C
expected=b534d532725bff99c55ed8ba7ece7b0eee83ce67550ed51d90c07699092160e8
if command -v sha256sum >/dev/null; then
  checksum() { sha256sum "$@"; }
else
  checksum() { shasum -a 256 "$@"; }
fi
actual="$(cd "$sdk" && checksum Cargo.toml plugin-sdk/Cargo.toml plugin-sdk/src/*.rs | checksum | cut -d' ' -f1)"
if [[ "$actual" != "$expected" ]]; then
  printf 'Incompatible SDK sources. Expected sha256 %s, found %s\n' "$expected" "$actual" >&2
  exit 1
fi
mkdir -p .artifacts
if [[ -L .artifacts/sdk ]]; then
  unlink .artifacts/sdk
fi
ln -s "$sdk" .artifacts/sdk
