#!/usr/bin/env bash
# The workbench stays unaware of the plugin. Inject only a test file through Go's overlay.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${LITHE_IDE_DIR:?Set LITHE_IDE_DIR to the matching desktop checkout}"
: "${LITHE_CORE_RUST_DIR:?Set LITHE_CORE_RUST_DIR to the matching Core checkout}"
export TEAMS_ARCHIVE="$PWD/.artifacts/teams.zip"
export LITHE_VISUAL_OUTPUT_DIR="$PWD/.artifacts/screens"
mkdir -p "$LITHE_VISUAL_OUTPUT_DIR"
test -s "$TEAMS_ARCHIVE"
python3 - <<'PY'
import json, pathlib, os
d = pathlib.Path(os.environ["LITHE_IDE_DIR"]).resolve() / "desktop/internal/workbench"
files = {str(d/src.name):str(src.resolve()) for src in pathlib.Path("tests/headless").glob("*_test.go")}
for package in ("logwindow", "pluginservice"):
    files.update({str(d.parent/package/src.name):str(src.resolve()) for src in pathlib.Path("tests/headless",package).glob("*_test.go")})
pathlib.Path(".artifacts/overlay.json").write_text(json.dumps({"Replace":files}))
PY
overlay="$PWD/.artifacts/overlay.json"
cd "$LITHE_IDE_DIR"
if [[ "${1:-}" == --compile ]]; then
  exec scripts/desktop/desktop-go.sh test -tags "vivahead lithevisual" -overlay="$overlay" -c -o "$2" ./internal/workbench
fi
if [[ "${1:-}" != --logs ]]; then
  scripts/desktop/desktop-go.sh test -tags "vivahead lithevisual" -overlay="$overlay" \
    -count=1 -timeout=40s -run "^TestTeamsRejectIncompatiblePackage$" -v ./internal/pluginservice
  if [[ "${1:-}" == --install ]]; then exit 0; fi
  scripts/desktop/desktop-go.sh test -tags "vivahead lithevisual" -overlay="$overlay" \
    -count=1 -timeout=120s -run '^TestTeams(Workbench|CollaborationFiles|Discussion|FreeCollaboration)$' -v ./internal/workbench
fi
exec scripts/desktop/desktop-go.sh test -tags "vivahead lithevisual" -overlay="$overlay" \
  -count=1 -timeout=40s -run '^TestTeamsLogWindow$' -v ./internal/logwindow
