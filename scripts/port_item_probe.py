"""Compare release item registrations to effective defaults in trusted native packages."""

import fnmatch
import json
import re

import port_probe
from port_native import analyze_many

PROBE = "port-item-probe"
DEPENDENCIES = b'fastnbt = "2.6.3"\nserde_json = "1"\n'
RESULTS = {"R": "registered", "Y": "match", "N": "missing item", "X": "item unavailable",
           "C": "missing component", "V": "different value", "T": "missing membership", "E": "unreadable"}


def fields(spec):
    components = spec["components"].copy()
    components.setdefault("minecraft:max_stack_size", 64)
    # The reader knows whether the standard item has food, including its absence.
    components.setdefault("minecraft:food", None)
    if "minecraft:consumable" in components:
        components["minecraft:consumable"] = {"on_consume_effects": [], **components["minecraft:consumable"]}
    if spec.get("meat"):
        components["#minecraft:meat"] = True
    if remainder := spec.get("crafting_remainder"):
        components["crafting_remainder"] = remainder
    return components


def add_item(key, expected, checks, rows, reason=None):
    registration = dict(id=key, field="registry")
    if reason:
        registration["reason"] = reason
    checks.append(registration)
    checks.extend(dict(id=key, field=name, expected=value) for name, value in expected.items())
    # A list preserves the order of checks when the Rust reader parses the row.
    rows.append(key + "\t" + json.dumps(list(expected.items()), separators=(",", ":")) + "\n")


def build(directory, items):
    checks, rows = [], []
    for key, spec in sorted(items.items()):
        add_item(key, fields(spec), checks, rows)
        if len(checks) > 250_000:
            raise ValueError("more than 250000 item checks, split the trial")
    port_probe.build_probe(directory, PROBE, "items", rows, DEPENDENCIES)
    return checks


def prepare(entries, directory, packages, patterns):
    indexed = analyze_many((record["jar"] for record in entries), ("items",))
    reports, queries, rows = [], [], []
    matched, seen = set(), set()
    for report, _, kinds in port_probe.stage_releases(entries, directory, packages, PROBE, indexed):
        supported, skipped = kinds["items"]
        ids = supported.keys() | skipped.keys()
        selected = set()
        for pattern in patterns or ["*"]:
            if found := fnmatch.filter(ids, pattern):
                matched.add(pattern)
                selected.update(found)
        checks, review = [], []
        for key in sorted(selected):
            if len(key) > 256 or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", key) or skipped.get(key) in {
                    "ambiguous registration", "invalid resource key"}:
                review.append(dict(id=key, reason=skipped.get(key, "invalid resource key")))
                continue
            if key in seen:
                raise ValueError(f"multiple releases declare {key}")
            seen.add(key)
            expected = fields(supported[key]) if key in supported else {}
            add_item(key, expected, checks, rows, skipped.get(key))
            if len(queries) + len(checks) > 250_000:
                raise ValueError("more than 250000 item checks, narrow the selection")
        reports.append(dict(report, checks=checks, review=review))
        queries.extend(checks)
    if missing := set(patterns) - matched:
        raise ValueError(f"no recognized item matched {min(missing)!r}")
    port_probe.build_probe(directory, PROBE, "items", rows, DEPENDENCIES)
    return reports, queries


def apply_results(log, queries):
    for check, status in port_probe.responses("items", log, queries, RESULTS):
        if (check["field"] == "registry") != (status in {"registered", "missing item"}):
            raise ValueError("invalid item registration result")
        if status == "registered" and "reason" in check:
            status = "registered only"
        check["status"] = status


def verify(entries, args):
    return port_probe.run("items", PROBE, entries, args, prepare, apply_results,
                          {"registered", "registered only", "match"})
