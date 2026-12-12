"""Summarize observations without imposing a timing or resident-memory threshold."""
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import zipfile

artifacts = Path(".artifacts").resolve()
binary = artifacts / "workbench.test"
results = []
manifest = json.loads(Path("plugin.json").read_text())
identity = manifest["id"]

with tempfile.TemporaryDirectory(dir=artifacts) as seed:
    directory = Path(seed, identity, manifest["version"])
    (directory / "bin").mkdir(parents=True)
    with zipfile.ZipFile(artifacts / "teams.zip") as package:
        for entry in ("plugin.json", "bin/backend"):
            (directory / entry).write_bytes(package.read(identity + "/" + entry))
    (directory / "bin/backend").chmod(0o755)
    for iteration in range(20):
        # Alternate to avoid consistently giving one group a warmer cache.
        for mode in (("absent", "enabled") if iteration % 2 == 0 else ("enabled", "absent")):
            env = dict(os.environ, TEAMS_SAMPLE=mode, TEAMS_PROFILE_SEED=seed)
            process = subprocess.run(
                [binary, "-test.v", "-test.timeout=45s", "-test.run=^TestProfileTeams$"],
                env=env, cwd=Path(os.environ["LITHE_IDE_DIR"], "desktop/internal/workbench"),
                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=55,
            )
            if process.returncode:
                raise SystemExit(process.stdout)
            records = []
            for line in process.stdout.splitlines():
                if "TEAMS_SAMPLE " not in line:
                    continue
                group, phase, us, host, plugin, db = line.split("TEAMS_SAMPLE ")[1].split()
                records.append(dict(trial=iteration + 1, mode=group, stage=phase, us=int(us),
                                    host_kib=int(host), plugin_kib=int(plugin), databases=int(db)))
            if len(records) != (1 if mode == "absent" else 5):
                raise SystemExit("Missing stage\n" + process.stdout)
            results.extend(records)

summary = {}
for key in dict.fromkeys((row["mode"], row["stage"]) for row in results):
    selected = [row for row in results if (row["mode"], row["stage"]) == key]
    summary["/".join(key)] = {
        metric: median(row[metric] for row in selected)
        for metric in ("us", "host_kib", "plugin_kib", "databases")
    }
# Pair fresh launches from the same iteration. The spread is important:
# the workbench RSS includes shared pages and varies even without the plugin.
pairs = {}
for metric in ("us", "host_kib"):
    diffs = []
    for number in sorted({row["trial"] for row in results}):
        pair = {row["mode"]: row[metric] for row in results
                if row["trial"] == number and row["stage"] == "startup"}
        diffs.append(pair["enabled"] - pair["absent"])
    pairs[metric] = {"median": median(diffs), "min": min(diffs), "max": max(diffs)}
report = {"median": summary, "paired_startup_delta": pairs, "samples": results}
(artifacts / "profile.json").write_text(json.dumps(report, indent=2) + "\n")
print(json.dumps(summary, indent=2))
