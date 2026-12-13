"""Run a disposable read-only checker against prebuilt native packages."""

import fnmatch
import hashlib
import json
import re
import shutil
import time
from collections import Counter
from pathlib import Path

from port_jar import Release, identifier, scaffold, write_files
from port_trial import build_and_run, new_workspace

CHUNK = 256


def stage(entries, directory, packages, patterns, probe, accepts):
    mods = directory / "mods"
    mods.mkdir()
    matched = set()
    for record in entries:
        name = Path(record["port"]).name
        if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", name) or not identifier(name) or name == probe:
            raise ValueError(f"invalid or reserved package {name!r}")
        target = mods / f"{name}.mmc"
        if target.exists():
            raise ValueError(f"duplicate package {name}")
        shutil.copyfile(packages / target.name, target)
        with target.open("rb") as file:
            package_hash = hashlib.file_digest(file, "sha256").hexdigest()
        release = Release(record["jar"])
        paths = [p for p in release.data if accepts(p)]
        selected = set()
        for pattern in patterns or ["*"]:
            if found := fnmatch.filter(paths, pattern):
                selected.update(found)
                matched.add(pattern)
        report = dict(package=name, package_sha256=package_hash, jar=record["jar"], sha256=release.sha256)
        yield report, release, sorted(selected)
    if missing := set(patterns) - matched:
        raise ValueError(f"no release path matched {min(missing)!r}")


def build_probe(directory, probe, name, rows, dependencies=b""):
    data = "".join(rows).encode()
    if not data or len(data) > 16 << 20:
        raise ValueError(f"select supported {name} entries with at most 16 MiB of probe data")
    port = directory / "crates" / probe
    files = scaffold(port)
    files[port / "Cargo.toml"] += dependencies
    files[port / "src/lib.rs"] = Path(__file__).with_name(f"port_{name}.rs.in").read_bytes()
    files[port / f"src/{name}.tsv"] = data
    write_files(files)


def scenario(name, reports, count):
    loaded = " && ".join(rf"moddedmc: loaded {r['package']}\s" for r in reports)
    lines = ["start", "expect-all " + loaded, f"cmd port_check_{name}"]
    # Replies can arrive out of order. One await-all collects them by index.
    responses = []
    for offset in range(0, count, CHUNK):
        size = min(count - offset, CHUNK)
        responses.append(f"port_{name} {offset // CHUNK} [A-Z]{{{size}}}$")
    lines += ["await-all 30 " + " && ".join(responses), "stop"]
    return "\n".join(lines) + "\n"


def responses(name, log, queries, results):
    replies = re.findall(rf"(?m)^  ok: .*?port_{name} (\d+) ([A-Z]+)\s*$", log)
    if len(replies) != (len(queries) + CHUNK - 1) // CHUNK:
        raise ValueError(f"incomplete {name} probe response")
    for index, (chunk, statuses) in enumerate(replies):
        expected = queries[index * CHUNK:(index + 1) * CHUNK]
        if int(chunk) != index or len(statuses) != len(expected) or set(statuses) - results.keys():
            raise ValueError(f"invalid {name} probe response for chunk {index}")
        for group, status in zip(expected, statuses):
            yield group, results[status]


def run(name, probe, entries, args, prepare, apply_results, success):
    start = time.monotonic()
    directory = new_workspace(name + "-")
    reports, queries = prepare(entries, directory, getattr(args, "verify_" + name), args.select)
    recipe = directory / f"{name}.txt"
    recipe.write_text(scenario(name, reports, len(queries)), encoding="utf-8")
    built = build_and_run(directory, [probe], recipe, args, [r["jar"] for r in reports])
    apply_results((directory / "scenario.log").read_text(encoding="utf-8"), queries)
    totals = Counter()
    for report in reports:
        counts = Counter(check["status"] for check in report["checks"])
        counts["review"] = len(report["review"])
        report["counts"] = counts
        totals.update(counts)
    gaps = sum(value for key, value in totals.items() if key not in success)
    result = dict(output=str(directory), packages=reports, counts=totals, distinct_checks=len(queries),
                  total_seconds=round(time.monotonic() - start, 2), server_seconds=round(time.monotonic() - built, 2))
    text = json.dumps(result, sort_keys=True, indent=2)
    (directory / "results.json").write_text(text, encoding="utf-8")
    if args.json:
        print(text)
    else:
        print(f"Checked {len(queries)} distinct {name.removesuffix('s')} queries in {result['total_seconds']} s.")
        for report in reports:
            print(report["package"], ", ".join(f"{n} {k}" for k, n in report["counts"].items() if n) or "no entries")
        print(f"See {directory / 'results.json'} for individual checks and skipped files.")
    return int(gaps > 0)
