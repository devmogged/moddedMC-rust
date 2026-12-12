"""Build the Pages feed from recent successful A/B runs on merged pull requests."""

import datetime
import io
import json
import math
import os
import re
import subprocess
import sys
import zipfile
from pathlib import Path

MAX_SAMPLE_BYTES = 16 * 1024
METRICS = {
    "tick_mean_ms": ("Tick mean", "ms"),
    "tick_p99_ms": ("Tick p99", "ms"),
    "cpu_seconds": ("CPU time", "s"),
    "steady_rss_mb": ("Steady RSS", "MB"),
    "peak_rss_mb": ("Peak RSS", "MB"),
    "wire_kib_per_min": ("Wire traffic", "KiB/min"),
    "storage_kib": ("World storage", "KiB"),
}


def github(path):
    return subprocess.check_output(["gh", "api", path], timeout=15)


def sample_from_zip(data):
    # Treat PR artifacts as data only. Never extract files or render supplied strings.
    if len(data) > MAX_SAMPLE_BYTES:
        raise ValueError("oversized archive")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        if archive.namelist() != ["perf-sample.json"]:
            raise ValueError("unexpected archive contents")
        with archive.open("perf-sample.json") as stream:
            raw = stream.read(MAX_SAMPLE_BYTES + 1)
    if len(raw) > MAX_SAMPLE_BYTES:
        raise ValueError("oversized sample")
    sample = json.loads(raw)
    if sample["schema"] != 1 or sample["pairs"] not in (2, 4):
        raise ValueError("unknown sample format")
    if type(sample["pr"]) is not int or sample["pr"] <= 0:
        raise ValueError("invalid pull request number")
    if not all(re.fullmatch("[0-9a-f]{40}", sample[key]) for key in ("sha", "base_sha")):
        raise ValueError("invalid revision")
    if sample["sha"] == sample["base_sha"]:
        raise ValueError("expected different builds")
    rows = sample["metrics"]
    if len(rows) != len(METRICS) or {row["key"] for row in rows} != METRICS.keys():
        raise ValueError("incomplete metrics")
    metrics = []
    for row in rows:
        name, unit = METRICS[row["key"]]
        for value in (row["base"], row["head"]):
            if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
                raise ValueError("invalid measurement")
        metrics.append(dict(name=name, unit=unit, base=row["base"], head=row["head"]))
    return dict(sha=sample["sha"], base_sha=sample["base_sha"], pr=sample["pr"],
                pairs=sample["pairs"], scenarios=[dict(name="CI item flood", metrics=metrics)])


def collect(repo, fetch=github):
    root = f"repos/{repo}"
    artifacts = json.loads(fetch(f"{root}/actions/artifacts?name=perf-gate-sample&per_page=20"))
    runs = []
    for artifact in artifacts["artifacts"]:
        try:
            if artifact["expired"] or artifact["size_in_bytes"] > MAX_SAMPLE_BYTES:
                continue
            run_id = artifact["workflow_run"]["id"]
            run = json.loads(fetch(f"{root}/actions/runs/{run_id}"))
            if (run["event"] != "pull_request" or run["conclusion"] != "success"
                    or run["path"] != ".github/workflows/perf-gate.yml"
                    or run["head_repository"]["full_name"] != repo):
                continue
            sample = sample_from_zip(fetch(f"{root}/actions/artifacts/{artifact['id']}/zip"))
            pr = sample["pr"]
            pull = json.loads(fetch(f"{root}/pulls/{pr}"))
            if (not pull["merged_at"] or pull["base"]["ref"] != "main"
                    or pull["head"]["sha"] != run["head_sha"]):
                continue
            sample.update(url=f"https://github.com/{repo}/actions/runs/{run_id}",
                          completed_at=run["updated_at"], merged_sha=pull["merge_commit_sha"])
            runs.append(sample)
        except (KeyError, ValueError, TypeError, OverflowError, OSError, RuntimeError,
                subprocess.SubprocessError, zipfile.BadZipFile) as error:
            print(f"Skipping unavailable performance sample ({type(error).__name__})", file=sys.stderr)
    runs.sort(key=lambda run: run["completed_at"], reverse=True)
    latest = {}
    for run in runs:
        latest.setdefault(run["pr"], run)
    return list(latest.values())[:8]


if __name__ == "__main__":
    results = collect(os.environ["GITHUB_REPOSITORY"])
    feed = dict(schema=1, generated_at=datetime.datetime.now(datetime.timezone.utc).isoformat(), runs=results)
    Path("site/perf-latest.json").write_text(json.dumps(feed, allow_nan=False), encoding="utf-8")
    print(f"Published {len(results)} recent A/B samples")
