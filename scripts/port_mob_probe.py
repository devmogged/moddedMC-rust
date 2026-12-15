"""Observe native spawns in a disposable world and draft carrier choices for review."""

import fnmatch
import json
import math
import re
import time
from collections import Counter, defaultdict

import port_breeding
import port_diet_checks
import port_goals
import port_jar
import port_probe
import port_trial

PROBE = "port-mob-probe"
LIMIT = 256


def indexed(entries):
    for row in port_goals.batch(entries, with_sounds=True)["releases"]:
        release = port_jar.Release(row["jar"], normalize=False)
        if row["sha256"] != release.sha256:
            raise ValueError("release changed during mob analysis")
        yield release, row


def prepare(entries, directory, packages, patterns):
    records, reports, rows = [], [], []
    matched, seen = set(), set()
    staged = port_probe.stage_releases(entries, directory, packages, PROBE, indexed(entries))
    for report, release, row in staged:
        catalog = row["entities"]
        ids = set()
        for pattern in patterns or ["*"]:
            if found := fnmatch.filter(catalog["supported"], pattern):
                matched.add(pattern)
                ids.update(found)
        eggs = defaultdict(list)
        for key, egg in catalog["eggs"].items():
            eggs[egg["entity"]].append((key, egg["rarity"]))
        checks = []
        for key in sorted(ids):
            if key in seen:
                raise ValueError(f"ambiguous native mob {key}")
            seen.add(key)
            if len(records) == LIMIT:
                raise ValueError(f"select at most {LIMIT} mobs with --select")
            spec = catalog["supported"][key]
            expected = dict(width=spec["size"][0], height=spec["size"][1], **spec["attributes"])
            if "eyes" in spec:
                expected["eyes"] = spec["eyes"]
            elif "default_eyes" in spec:
                expected["eyes"] = spec["default_eyes"]
            record = dict(id=key, expected=expected, factory=spec["class"], eggs=eggs[key])
            if breeding := row["breeding"]["species"].get(key):
                record["breeding"] = breeding
            rule = row["diets"]["suggestions"].get(key)
            if rule and rule["class"] == spec["class"]:
                record["diet"] = rule
                if "food" in rule["use"]:
                    food = row["diets"]["species"][key]["food"]
                    choices = list(port_diet_checks.foods(release, food))
                    example = next((item for item in choices if item != "minecraft:air"), None)
                    if example and "minecraft:paper" not in choices:
                        record["feeding"] = dict(feed=example, reject="minecraft:paper")
            for prop in ("ancestors", "geometry_methods", "default_eyes"):
                if prop in spec:
                    record[prop] = spec[prop]
            for name, source in (("goal", row), ("sound", row["sounds"])):
                proposal = source["suggestions"].get(key)
                if proposal and proposal["class"] == spec["class"]:
                    record[name] = proposal
            x, z = pen(len(records))
            rows.append("\t".join([key, str(x + 0.5), str(z + 0.5), *spec["attributes"]]) + "\n")
            checks.append(record)
            records.append(record)
        reports.append(dict(report, checks=checks, review=catalog["review"]))
    if missing := set(patterns) - matched:
        raise ValueError(f"no supported mob matched {min(missing)!r}")
    port_probe.build_probe(directory, PROBE, "mobs", rows)
    return reports, records


def pen(index):
    return 1032 + (index % 16) * 16, 1032 + (index // 16) * 16


def scenario(reports, count, support):
    loaded = dict.fromkeys(r["package"] for r in reports)
    markers = [rf"moddedmc: loaded {p}\s" for p in (*loaded, *support)]
    markers.append(r"moddedmc: registered command /port_check_mobs\s")
    x, _ = pen(min(15, count - 1))
    _, z = pen(count - 1)
    lines = ["start", "await-all 30 " + " && ".join(markers), "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", f"cmd forceload add 1024 1024 {x} {z}"]
    for i in range(count):
        x, z = pen(i)
        lines.extend([f"await-cmd 45 ^Test passed && execute if loaded {x} 152 {z}",
                      f"cmd fill {x-6} 151 {z-6} {x+6} 151 {z+6} minecraft:stone",
                      f"cmd fill {x-6} 152 {z-6} {x+6} 174 {z+6} minecraft:air"])
    replies = [f"^port_mobs {i} " for i in range(count)]
    lines.extend(["cmd tick freeze", "await 8 The game is frozen", "cmd port_check_mobs",
                  "await-all 30 " + " && ".join(replies), "cmd tick unfreeze",
                  "reject (?i)panicked|trapped|failed to register", "stop", ""])
    return "\n".join(lines)


def apply_results(log, records):
    replies = re.findall(r"(?m)^  ok: port_mobs (\d+) (.+)$", log)
    if len(replies) != len(records):
        raise ValueError("incomplete mob probe response")
    for index, ((number, reply), row) in enumerate(zip(replies, records, strict=True)):
        if str(index) != number:
            raise ValueError("unexpected mob probe response order")
        if reply == "missing":
            row["status"] = "missing spawn"
            continue
        carrier, *values = reply.split()
        fields = ["width", "height", "eyes", *(k for k in row["expected"] if ":" in k)]
        if not re.fullmatch(r"minecraft:[a-z0-9_]+", carrier) or len(fields) != len(values):
            raise ValueError(f"invalid native measurements for {row['id']}")
        actual = {key: float(v) if v != "-" else None for key, v in zip(fields, values, strict=True)}
        if any(v is not None and not math.isfinite(v) for v in actual.values()):
            raise ValueError("non-finite mob measurement")
        if any(actual[k] is None or actual[k] <= 0 for k in fields[:3]):
            raise ValueError(f"invalid native body for {row['id']}")
        changes = [k for k, value in row["expected"].items() if actual[k] is None
                   or not math.isclose(value, actual[k], rel_tol=1e-6, abs_tol=1e-7)]
        status = "differs" if changes else "matches"
        if changes and row.get("geometry_methods") and not set(changes).difference(fields[:3]):
            status = "review geometry"
        row.update(carrier=carrier, observed=actual, differences=changes, status=status)


def proposals(reports):
    """A carrier and eye height are observations, never proof of Java AI or geometry."""
    groups = defaultdict(lambda: defaultdict(dict))
    for report in reports:
        for record in report["checks"]:
            kind = record["id"]
            if "diet" in record and "carrier" in record:
                groups[report["package"]]["diet"][kind] = record["diet"]
                if "feeding" in record:
                    groups[report["package"]]["diet-checks"][kind] = dict(
                        record["feeding"], carrier=record["carrier"])
            if "observed" not in record:
                continue
            if "goal" in record:
                goal = port_breeding.draft(record["goal"], record["carrier"], record.get("breeding"))
                if goal:
                    groups[report["package"]]["goal"][kind] = goal
            if record.get("geometry_methods"):
                continue
            rule = {"class": record["factory"], "carrier": record["carrier"]}
            if "eyes" not in record["expected"]:
                eyes = record["observed"]["eyes"]
                if eyes is None or not 0 < eyes <= record["expected"]["height"]:
                    continue
                rule["eyes"] = eyes
            draft = groups[report["package"]]
            draft["registration"][kind] = rule
            if len(record["eggs"]) != 1 or record["eggs"][0][1] != "common":
                continue
            draft["entity"][kind] = dict(rule, egg=record["eggs"][0][0])
            if "sound" in record:
                draft["sound"][kind] = dict(record["sound"], carrier=record["carrier"])
    return groups


def verify(entries, args):
    start = time.monotonic()
    directory = port_trial.new_workspace("mobs-")
    reports, records = prepare(entries, directory, args.verify_mobs, args.select)
    support = {p: port_probe.stage_package(p, directory, args.verify_mobs, PROBE) for p in args.with_package}
    script = directory / "mobs.txt"
    script.write_text(scenario(reports, len(records), support), encoding="utf-8")
    port_trial.build_and_run(directory, [PROBE], script, args, [r["jar"] for r in reports])
    apply_results((directory / "scenario.log").read_text(encoding="utf-8", errors="replace"), records)
    drafts = proposals(reports)
    files = {}
    for package, groups in drafts.items():
        for name, data in groups.items():
            file = "diet-checks.json" if name == "diet-checks" else f"{name}-rules.json"
            files[directory / "drafts" / package / file] = (json.dumps(data, indent=2) + "\n").encode()
    counts = Counter(row["status"] for row in records)
    result = dict(output=str(directory), packages=reports, support_packages=support, counts=counts,
                  drafts=sum(len(r["entity"]) for r in drafts.values()),
                  registrations=sum(len(r["registration"]) for r in drafts.values()),
                  seconds=round(time.monotonic() - start, 2))
    output = json.dumps(result, indent=2)
    port_jar.write_files({**files, directory / "results.json": output.encode()})
    if args.json:
        print(output)
    else:
        print(f"Checked {len(records)} native spawns in {result['seconds']} s. {dict(counts)}")
        print(f"Review {result['registrations']} registrations, {result['drafts']} with eggs, in {directory}.")
    return int(counts["matches"] != len(records))
