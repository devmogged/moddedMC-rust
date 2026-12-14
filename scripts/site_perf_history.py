"""Build site/perf-history.json from the perf-history branch written by .github/workflows/perf-suite.yml."""

import datetime
import json
import math
import os
import re
import subprocess
import sys
from pathlib import Path

MAX_RECORDS = 120
MAX_HISTORY_BYTES = 64 * 1024 * 1024
SETS = ("none", "create", "full")
METRICS = (
    "boot_fresh_s", "boot_restart_s", "join_s", "join_bytes", "tps", "cpu_pct_of_core",
    "tick_mean_ms", "tick_p50_ms", "tick_p95_ms", "tick_p99_ms", "tick_max_ms",
    "steady_rss_mb", "steady_private_mb", "peak_rss_mb", "wire_kib_per_min_per_player",
    "loaded_chunks", "storage_mb", "stored_chunks", "bytes_per_chunk", "warn_lines", "error_lines",
)


def fetch(repo):
    return subprocess.check_output(
        ["gh", "api", "-H", "Accept: application/vnd.github.raw",
         f"repos/{repo}/contents/history.jsonl?ref=perf-history"], timeout=60)


def number(value):
    if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
        raise ValueError("invalid measurement")
    return round(value, 4)


def record(raw):
    # The branch is written by CI, but treat it as data: keep known fields only and check every value.
    if raw["schema"] != 1 or not re.fullmatch("[0-9a-f]{40}", raw["commit"]):
        raise ValueError("unknown record")
    date = datetime.datetime.fromisoformat(raw["date"].replace("Z", "+00:00")).astimezone(datetime.timezone.utc)
    url = raw.get("run_url", "")
    if url and not re.fullmatch(r"https://github\.com/[\w.-]+/[\w.-]+/actions/runs/\d+", url):
        raise ValueError("invalid run URL")
    runner = raw["runner"]
    results = []
    for result in raw["results"]:
        if result["set"] not in SETS or not re.fullmatch(r"[a-z0-9-]+(/[a-z0-9-]+)?", result["scenario"]):
            raise ValueError("invalid scenario")
        entry = dict(set=result["set"], scenario=result["scenario"], ok=result["ok"] is True)
        if entry["ok"]:
            entry["metrics"] = {key: number(value) for key, value in result.get("metrics", {}).items() if key in METRICS}
            entry["notes"] = [str(note)[:200] for note in result.get("log_notes", [])[:8]]
        else:
            entry["error"] = str(result.get("error", ""))[:300]
        results.append(entry)
    return dict(commit=raw["commit"], date=date.isoformat(), url=url,
                runner=dict(cpu=str(runner["cpu"])[:120], cores=int(runner["logical_processors"])),
                mods={key: int(raw["mod_sets"][key]) for key in SETS}, results=results)


def build(text):
    records = []
    for line in text.splitlines():
        if not line.strip():
            continue
        try:
            records.append(record(json.loads(line)))
        except (KeyError, ValueError, TypeError, AttributeError) as error:
            print(f"Skipping an unreadable suite record ({type(error).__name__})", file=sys.stderr)
    return records[-MAX_RECORDS:]


if __name__ == "__main__":
    try:
        data = fetch(os.environ["GITHUB_REPOSITORY"])
        if len(data) > MAX_HISTORY_BYTES:
            raise ValueError("oversized history")
        records = build(data.decode("utf-8"))
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        print(f"No suite history yet ({type(error).__name__})", file=sys.stderr)
        records = []
    feed = dict(schema=1, generated_at=datetime.datetime.now(datetime.timezone.utc).isoformat(), runs=records)
    Path("site/perf-history.json").write_text(json.dumps(feed, allow_nan=False), encoding="utf-8")
    print(f"Published {len(records)} suite records")
