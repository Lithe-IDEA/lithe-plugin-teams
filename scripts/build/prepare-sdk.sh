#!/usr/bin/env bash
# Use the exact local SDK for this unreleased protocol extension, without vendoring it.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${LITHE_CORE_RUST_DIR:?Set LITHE_CORE_RUST_DIR to the matching Lithe-core-rust checkout}"
sdk="$(cd "$LITHE_CORE_RUST_DIR/shared/plugins/sdk/rust" && pwd -P)"
export LC_ALL=C
expected=302be66d03edfed3cab006c691d1191c0d168bb44471d583ca071a7b8e8fcb5d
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
