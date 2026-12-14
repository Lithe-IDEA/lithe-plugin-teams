#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
scripts/build/prepare-sdk.sh
args=()
profile=debug
case "${1:-release}" in
  debug) ;;
  release) args+=(--release); profile=release ;;
  *) echo "usage: $0 [debug|release]" >&2; exit 2 ;;
esac
cargo build --locked ${args[@]+"${args[@]}"}
python3 - "$profile" <<'PY'
import json, os, pathlib, sys, zipfile
manifest = json.loads(pathlib.Path("plugin.json").read_text(encoding="utf-8"))
name = manifest["id"]
exe = ".exe" if os.name == "nt" else ""
binary = pathlib.Path("target", sys.argv[1], "lithe-plugin-teams" + exe)
if exe:
    manifest["backend"]["launch"]["path"] += exe
out = pathlib.Path(".artifacts/teams.zip")
with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as package:
    for path, mode, content in [
        ("plugin.json", 0o644, json.dumps(manifest, indent=2).encode()),
        ("bin/backend" + exe, 0o755, binary.read_bytes()),
    ]:
        info = zipfile.ZipInfo(name + "/" + path)
        info.create_system = 3
        info.external_attr = (0o100000 | mode) << 16
        package.writestr(info, content, compress_type=zipfile.ZIP_DEFLATED)
print(out.resolve())
PY
