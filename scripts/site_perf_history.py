"""Build site/perf-history.json from the perf-history branch written by .github/workflows/perf-suite.yml."""

import datetime
import json
import math
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path

MAX_RECORDS = 120
MAX_HISTORY_BYTES = 64 * 1024 * 1024
SETS = ("none", "create", "full")
METRICS = (
    "boot_fresh_s", "boot_restart_s", "join_s", "join_bytes", "tps", "cpu_seconds", "cpu_pct_of_core",
    "tick_mean_ms", "tick_p50_ms", "tick_p95_ms", "tick_p99_ms", "tick_max_ms",
    "steady_rss_mb", "steady_private_mb", "peak_rss_mb", "wire_kib_per_min_per_player",
    "loaded_chunks", "storage_mb", "stored_chunks", "bytes_per_chunk", "warn_lines", "error_lines",
    "end_items", "end_xp_orbs", "end_perf_mobs", "timed_ticks",
)


def fetch(repo):
    return subprocess.check_output(
        ["gh", "api", "-H", "Accept: application/vnd.github.raw",
         f"repos/{repo}/contents/history.jsonl?ref=perf-history"], timeout=60)


def number(value):
    if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
        raise ValueError("invalid measurement")
    return round(value, 6)


def revision(value):
    if not re.fullmatch("[0-9a-f]{40}", value):
        raise ValueError("invalid revision")
    return value


def comparison(raw):
    ref = raw["reference"]
    if ref["main"] != raw["commit"] or ref["commit"] == raw["commit"]:
        raise ValueError("reference does not belong to the measured main")
    merges = [dict(pr=m["pr"], commit=revision(m["commit"])) for m in ref["merges"]]
    if (len(merges) != 10 or any(type(m["pr"]) is not int or m["pr"] < 1 for m in merges)
            or len({m["pr"] for m in merges}) != 10 or len({m["commit"] for m in merges}) != 10
            or ref["commit"] in {m["commit"] for m in merges}):
        raise ValueError("expected ten distinct merged performance PRs")
    if not re.fullmatch(r"\d+\.\d+(?:\.\d+)?", raw["java_version"]):
        raise ValueError("invalid Java server version")
    hashes = {name: raw["artifacts"][name] for name in ("main", "previous", "java", "bot")}
    if not all(re.fullmatch("[0-9a-f]{64}", v) for v in hashes.values()):
        raise ValueError("invalid artifact digest")
    archives = {}
    if "archives" in raw:
        for role, count in (("main", raw["mod_sets"]["full"]), ("previous", raw["previous_mod_count"])):
            files = raw["archives"][role]
            if len(files) != count or not all(re.fullmatch("[a-z0-9_.-]+", key)
                                              and re.fullmatch("[0-9a-f]{64}", digest)
                                              for key, digest in files.items()):
                raise ValueError("invalid mod archive manifest")
            archives[role] = files
    return dict(reference=dict(commit=revision(ref["commit"]), merges=merges),
                java_version=raw["java_version"], previous_mod_count=int(raw["previous_mod_count"]),
                artifacts=hashes, archives=archives)


def record(raw):
    # The branch is written by CI, but treat it as data: keep known fields only and check every value.
    if raw["schema"] not in (1, 2):
        raise ValueError("unknown record")
    extra = comparison(raw) if raw["schema"] == 2 else {}
    date = datetime.datetime.fromisoformat(raw["date"].replace("Z", "+00:00")).astimezone(datetime.timezone.utc)
    url = raw.get("run_url", "")
    if url and not re.fullmatch(r"https://github\.com/[\w.-]+/[\w.-]+/actions/runs/\d+", url):
        raise ValueError("invalid run URL")
    runner = raw["runner"]
    results = []
    seen = set()
    for result in raw["results"]:
        subject = result["subject"] if extra else "main"
        key = (subject, result["set"], result["scenario"])
        if (subject not in ("java", "main", "previous") or key in seen
                or (subject == "java" and result["set"] != "none")
                or (result["set"] not in SETS and not re.fullmatch(r"mod/[a-z0-9_.-]+", result["set"]))
                or not re.fullmatch(r"[a-z0-9-]+(/[a-z0-9-]+)?", result["scenario"])):
            raise ValueError("invalid scenario")
        seen.add(key)
        entry = dict(subject=subject, set=result["set"], scenario=result["scenario"], ok=result["ok"] is True)
        if result.get("mods"):
            entry["mods"] = [m for m in result["mods"] if re.fullmatch("[a-z0-9_.-]+", m)]
        if entry["ok"]:
            samples = [result.get("metrics", {}), *result.get("repeats", [])]
            values = [{k: number(v) for k, v in sample.items() if k in METRICS and v is not None}
                      for sample in samples]
            if len(values) > 1:
                if result["scenario"] != "perf-boot" or len(values) > 5:
                    raise ValueError("unexpected repeated measurements")
                entry["boot_pairs"] = [{k: sample[k] for k in ("boot_fresh_s", "boot_restart_s")}
                                       for sample in values]
            entry["metrics"] = {k: statistics.median(s[k] for s in values)
                                for k in values[0] if all(k in s for s in values)}
            entry["notes"] = [str(note)[:200] for note in result.get("log_notes", [])[:8]]
        else:
            entry["error"] = str(result.get("error", "")).split(" See ")[0][:300]
        results.append(entry)
    settings = {key: int(raw["settings"][key]) for key in ("seed", "view_distance", "simulation_distance")}
    return dict(commit=revision(raw["commit"]), date=date.isoformat(), url=url, settings=settings, **extra,
                runner=dict(cpu=str(runner["cpu"])[:120], cores=int(runner["logical_processors"]),
                            os=str(runner.get("os", ""))[:80]),
                mods={key: int(raw["mod_sets"][key]) for key in SETS}, results=results)


def build(text):
    records = []
    for line in text.splitlines():
        if not line.strip():
            continue
        try:
            records.append(record(json.loads(line)))
        except (KeyError, ValueError, TypeError, AttributeError, OverflowError) as error:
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
