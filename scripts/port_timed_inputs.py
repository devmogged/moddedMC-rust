#!/usr/bin/env python3
"""Compare an opt-in timed input family in a reference JAR and candidate .mmc.

Some custom reload listeners select a folder rather than a recipe type.
Only inspect direct one-slot item/tag -> one fixed output declarations.
A matching declaration is NOT evidence of item availability, time semantics,
tag membership, consumption, reload, or actual native gameplay.

Example: python scripts/port_timed_inputs.py example.jar example.mmc --directory capsid_recipes
Exit 0 for matching declarations, 1 for differences or manual review, 2 for invalid input.
"""

import argparse
import json
import zipfile
from collections import Counter
from pathlib import Path

from port_crafting import item, simple_result
from port_jar import CONDITIONS, LEGACY, Release, identifier


def shape(value):
    if not isinstance(value, dict):
        raise ValueError("expected an object")
    if value.keys() & CONDITIONS:
        raise ValueError("review loader conditions")
    if value.keys() != {"ingredients", "result", "time"}:
        raise ValueError("expected ingredients, result and time only")
    inputs = value["ingredients"]
    if not isinstance(inputs, list) or len(inputs) != 1:
        raise ValueError("expected one ingredient")
    source = inputs[0]
    if not isinstance(source, dict) or source.keys() not in ({"item"}, {"tag"}):
        raise ValueError("expected a direct item or tag")
    key = next(iter(source))
    ingredient = item(source[key])
    result, count = simple_result(value)
    if "item" not in value["result"]:
        raise ValueError("expected result.item")
    ticks = value["time"]
    if type(ticks) is not int or not 1 <= ticks < 2**31:
        raise ValueError("expected a positive 32-bit integer duration")
    return {key: ingredient, "result": result, "count": count, "time": ticks}


def family(release, directory):
    if (not isinstance(directory, str) or not identifier(directory)
            or directory in {*LEGACY, *LEGACY.values(), "tags"}):
        raise ValueError("select one custom data folder")
    paths = {}
    for path in sorted(release.data):
        if path.split("/")[1] != directory:
            continue
        try:
            if path in release.issues:
                raise ValueError(release.issues[path])
            paths[path] = shape(release.data[path][0])
        except ValueError as e:
            paths[path] = {"review": str(e)[:512]}
    return paths


def compare(reference, candidate, directory):
    before = family(reference, directory)
    if not before:
        raise ValueError(f"no data/*/{directory}/**.json in reference")
    after = family(candidate, directory)
    records = []
    for path in sorted(before.keys() | after.keys()):
        previous, current = before.get(path), after.get(path)
        if "review" in (previous or {}) or "review" in (current or {}):
            status = "review"
        elif previous is None:
            status = "additional"
        elif current is None:
            status = "missing"
        elif previous != current:
            status = "changed"
        else:
            status = "matched"
        records.append(dict(path=path, status=status, reference=previous, candidate=current))
    return dict(reference_sha256=reference.sha256, candidate_sha256=candidate.sha256,
                directory=directory, scope="package declarations only; native behavior unobserved",
                counts=dict(Counter(row["status"] for row in records)), records=records)


def emit_reviewed(reference, directory, expected_sha256, output):
    """Materialize only the bounded portable one-slot shape into a new data tree."""
    if reference.sha256 != expected_sha256:
        raise ValueError("release SHA-256 does not match the reviewed pin")
    entries = family(reference, directory)
    if not entries:
        raise ValueError(f"no data/*/{directory}/**.json in reference")
    documents = {}
    for path, entry in entries.items():
        if "review" in entry:
            raise ValueError(f"{path}: {entry['review']}")
        if not (entry["count"] == 1 and 1 <= entry["time"] < 32767
                and entry["result"] != "minecraft:air"):
            raise ValueError(f"{path}: expected exactly one output, a supported duration and a nonempty result")
        key = "tag" if "tag" in entry else "item"
        documents[path] = {
            "ingredients": [{key: entry[key]}],
            "result": {"item": entry["result"], "count": entry["count"]},
            "time": entry["time"],
        }

    output.mkdir(exist_ok=False)
    for path, doc in documents.items():
        # Release canonical paths have already rejected traversal and non-portable names.
        dest = output / "data" / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("x", encoding="utf-8", newline="\n") as handle:
            handle.write(json.dumps(doc, indent=2) + "\n")
    return dict(reference_sha256=reference.sha256, directory=directory,
                emitted=sorted(documents), scope="package declarations only; native behavior unobserved")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path, nargs="?")
    parser.add_argument("--directory", required=True, help="custom data folder, e.g. capsid_recipes")
    parser.add_argument("--emit-reviewed", type=Path,
                        help="write bounded one-slot declarations to a new output directory")
    parser.add_argument("--expected-sha256", help="required exact release pin when emitting")
    args = parser.parse_args()
    if args.emit_reviewed:
        if args.candidate or not args.expected_sha256:
            parser.error("emission needs --expected-sha256 and no candidate")
    elif not args.candidate or args.expected_sha256:
        parser.error("comparison requires a candidate, without --expected-sha256")
    try:
        reference = Release(args.reference, normalize=False)
        if args.emit_reviewed:
            report = emit_reviewed(reference, args.directory, args.expected_sha256,
                                   args.emit_reviewed)
        else:
            report = compare(reference, Release(args.candidate, normalize=False), args.directory)
    except (OSError, ValueError, zipfile.BadZipFile) as e:
        parser.error(str(e))
    print(json.dumps(report, indent=2, sort_keys=True))
    return int(any(row["status"] != "matched" for row in report.get("records", ())))


if __name__ == "__main__":
    raise SystemExit(main())
