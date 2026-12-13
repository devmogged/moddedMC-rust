"""Check release tag memberships against an isolated boot of trusted native packages."""

import fnmatch
import hashlib
import json
import re
import shutil
import time
from collections import Counter, defaultdict
from pathlib import Path

from port_jar import Release, identifier, reason, scaffold, tag_member, write_files
from port_trial import build_and_run, new_workspace

PROBE = "port-tag-probe"
CHUNK = 256
RESULTS = {"Y": "present", "N": "missing membership", "T": "unknown tag", "U": "unknown member",
           "R": "unregistered nested member", "E": "empty nested tag"}


def collect(release, paths, budget):
    checks, review = [], []
    for path in paths:
        value = release.data[path][0]
        problem = release.issues.get(path) or reason(path, value, set())
        if problem or not value["values"]:
            review.append(dict(path=path, reason=problem or "empty tag"))
            continue
        if len(checks) + len(value["values"]) > budget:
            raise ValueError("more than 250000 tag entries, narrow the selection")
        namespace, _, registry, name = path[:-5].split("/", 3)
        tag = f"{namespace}:{name}"
        for member in value["values"]:
            entry, required = tag_member(member)
            checks.append(dict(path=path, registry=registry, tag=tag, member=entry, required=required))
    return checks, review


def prepare(entries, directory, packages, patterns):
    reports, groups = [], defaultdict(lambda: defaultdict(list))
    mods = directory / "mods"
    mods.mkdir()
    matched = set()
    total = 0
    for record in entries:
        name = Path(record["port"]).name
        if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", name) or not identifier(name) or name == PROBE:
            raise ValueError(f"invalid or reserved package {name!r}")
        target = mods / f"{name}.mmc"
        if target.exists():
            raise ValueError(f"duplicate package {name}")
        shutil.copyfile(packages / target.name, target)
        with target.open("rb") as file:
            package_hash = hashlib.file_digest(file, "sha256").hexdigest()
        release = Release(record["jar"])
        paths = [p for p in release.data if p.split("/")[1:3] in (["tags", "block"], ["tags", "item"])]
        selected = set()
        for pattern in patterns or ["*"]:
            if found := fnmatch.filter(paths, pattern):
                selected.update(found)
                matched.add(pattern)
        checks, review = collect(release, sorted(selected), 250_000 - total)
        reports.append(dict(package=name, package_sha256=package_hash, jar=record["jar"], sha256=release.sha256,
                            checks=checks, review=review))
        total += len(checks)
        for check in checks:
            key = check["registry"], check["tag"]
            groups[key][check["member"]].append(check)
    if missing := set(patterns) - matched:
        raise ValueError(f"no release item or block tag matched {min(missing)!r}")
    if not groups:
        raise ValueError("no supported item or block tag entries in the selection")
    rows, queries = [], []
    for (registry, tag), members in sorted(groups.items()):
        rows.append("\t".join([registry, tag, *members]) + "\n")
        queries.extend(members.values())
    data = "".join(rows).encode()
    if len(data) > 16 << 20:
        raise ValueError("more than 16 MiB of tag data, narrow the selection")
    probe = directory / "crates" / PROBE
    files = scaffold(probe)
    files[probe / "src/lib.rs"] = Path(__file__).with_name("port_tags.rs.in").read_bytes()
    files[probe / "src/tags.tsv"] = data
    write_files(files)
    return reports, queries


def scenario(reports, count):
    loaded = " && ".join(rf"moddedmc: loaded {r['package']}\s" for r in reports)
    lines = ["start", "expect-all " + loaded, "cmd port_check_tags"]
    # Replies can arrive out of order. One await-all collects them by index.
    responses = []
    for offset in range(0, count, CHUNK):
        size = min(count - offset, CHUNK)
        responses.append(f"port_tags {offset // CHUNK} [A-Z]{{{size}}}$")
    lines += ["await-all 30 " + " && ".join(responses), "stop"]
    return "\n".join(lines) + "\n"


def apply_results(log, queries):
    replies = re.findall(r"(?m)^  ok: .*?port_tags (\d+) ([A-Z]+)\s*$", log)
    if len(replies) != (len(queries) + CHUNK - 1) // CHUNK:
        raise ValueError("incomplete tag probe response")
    for index, (chunk, statuses) in enumerate(replies):
        expected = queries[index * CHUNK:(index + 1) * CHUNK]
        if int(chunk) != index or len(statuses) != len(expected) or set(statuses) - RESULTS.keys():
            raise ValueError(f"invalid tag probe response for chunk {index}")
        for group, status in zip(expected, statuses):
            for check in group:
                optional = status == "U" and not check["required"]
                check["status"] = "optional absent" if optional else RESULTS[status]


def verify(entries, args):
    start = time.monotonic()
    directory = new_workspace("tags-")
    reports, queries = prepare(entries, directory, args.verify_tags, args.select)
    recipe = directory / "tags.txt"
    recipe.write_text(scenario(reports, len(queries)), encoding="utf-8")
    built = build_and_run(directory, [PROBE], recipe, args, [r["jar"] for r in reports])
    apply_results((directory / "scenario.log").read_text(encoding="utf-8"), queries)
    totals = Counter()
    for report in reports:
        counts = Counter(check["status"] for check in report["checks"])
        counts["review"] = len(report["review"])
        report["counts"] = counts
        totals.update(counts)
    gaps = sum(value for key, value in totals.items() if key not in ("present", "optional absent"))
    result = dict(output=str(directory), packages=reports, counts=totals, distinct_checks=len(queries),
                  total_seconds=round(time.monotonic() - start, 2), server_seconds=round(time.monotonic() - built, 2))
    text = json.dumps(result, sort_keys=True, indent=2)
    (directory / "results.json").write_text(text, encoding="utf-8")
    if args.json:
        print(text)
    else:
        print(f"Checked {len(queries)} distinct memberships in {result['total_seconds']} s.")
        for report in reports:
            print(report["package"], ", ".join(f"{n} {k}" for k, n in report["counts"].items() if n) or "no entries")
        print(f"See {directory / 'results.json'} for individual checks and skipped files.")
    return int(gaps > 0)
