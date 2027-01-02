"""Replay exact local releases and compare factory evidence without downloading or binding."""

import argparse
import hashlib
import json
import re
import sys
import zipfile
from collections import Counter
from pathlib import Path

import port_factories


def fingerprint(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


# These are additive source observations, not changes to legacy row identity.
TYPED_OPERAND_KEYS = ("arguments", "builder_operand")


def project_factory_rows(rows):
    """Keep every legacy key/order and bind additive evidence to the complete legacy row."""
    legacy, evidence = [], []
    for row in rows:
        core = {key: value for key, value in row.items() if key not in TYPED_OPERAND_KEYS}
        added = {key: row[key] for key in TYPED_OPERAND_KEYS if key in row}
        legacy.append(core)
        if added:
            evidence.append({"source": core, **added})
    return legacy, evidence


def summarize(report, *, include_typed=False):
    rows, typed = project_factory_rows(report["factories"])
    families = report.get("variant_families", [])
    serializers = report.get("serializer_holder_fields", [])
    recipe_serializers = report.get("crafting_serializer_factories", [])
    reviews = {"retained_remainder", "stateful_crafting_result"}
    recipe_sources = [{k: v for k, v in row.items() if k not in reviews} for row in recipe_serializers]
    stateful = [(row["id"], row["stateful_crafting_result"]) for row in recipe_serializers
                if "stateful_crafting_result" in row]
    retained = [(row["id"], row["retained_remainder"]) for row in recipe_serializers if "retained_remainder" in row]
    consumers = [(row["id"], use) for row in serializers for use in row.get("consumers", ())]
    serializer_sources = [{k: v for k, v in row.items() if k != "consumers"} for row in serializers]
    results = Counter()
    for site in families:
        count = len(site["variants"])
        kind = site.get("result", {}).get("flow", "review")
        results[kind] += count
    summary = dict(jar_sha256=report["sha256"], prior_rows=len(rows), prior_sha256=fingerprint(rows),
                variant_sites=len(families), variants=sum(results.values()),
                return_results=dict(results), variant_sha256=fingerprint(families),
                item_guards=len(report.get("item_guards", [])),
                item_guard_sha256=fingerprint(report.get("item_guards", [])),
                block_item_links=len(report.get("block_item_links", [])),
                block_item_sha256=fingerprint(report.get("block_item_links", [])),
                block_entity_factory_links=len(report.get("block_entity_factory_links", [])),
                block_entity_factory_sha256=fingerprint(report.get("block_entity_factory_links", [])),
                component_codec_fields=len(report.get("component_codec_fields", [])),
                component_codec_sha256=fingerprint(report.get("component_codec_fields", [])),
                serializer_holder_fields=len(report.get("serializer_holder_fields", [])),
                serializer_holder_sha256=fingerprint(serializer_sources),
                serializer_consumers=len(consumers), serializer_consumer_sha256=fingerprint(consumers),
                crafting_serializer_factories=len(recipe_serializers),
                crafting_serializer_sha256=fingerprint(recipe_sources),
                retained_crafting_remainders=len(retained), retained_crafting_sha256=fingerprint(retained),
                stateful_crafting_results=len(stateful), stateful_crafting_sha256=fingerprint(stateful),
                guarded_compost_sites=len(report.get("guarded_compost", [])),
                guarded_compost_sha256=fingerprint(report.get("guarded_compost", [])))
    if include_typed:
        summary["typed_factory_operands"] = dict(rows=len(typed), sha256=fingerprint(typed))
    return summary


def replay(lock, archives, *, include_typed=False):
    """Hash the existing archives before reading the static index; pin both byte identities."""
    if (not isinstance(lock, dict) or type(lock.get("format")) is not int or lock["format"] != 1
            or not isinstance(lock.get("releases"), list) or not 1 <= len(lock["releases"]) <= 32):
        raise ValueError("expected a format 1 release lock of at most 32 entries")
    rows = {}
    for release in lock["releases"]:
        if not isinstance(release, dict):
            raise ValueError("invalid locked release")
        slug, sha = release.get("slug"), release.get("sha512")
        if (not isinstance(slug, str) or not re.fullmatch(r"[a-z0-9_-]{1,96}", slug) or slug in rows
                or not isinstance(sha, str) or not re.fullmatch(r"[a-f0-9]{128}", sha)):
            raise ValueError("invalid or repeated release identity")
        jar = archives / (sha + ".jar")
        expect_size = release.get("size")
        if type(expect_size) is not int or jar.stat().st_size != expect_size:
            raise ValueError(f"{slug}: archive size does not match lock")
        pinned = hashlib.sha512()
        checked = hashlib.sha256()
        with jar.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1 << 20), b""):
                pinned.update(chunk)
                checked.update(chunk)
        if pinned.hexdigest() != sha:
            raise ValueError(f"{slug}: archive digest does not match lock")
        report, _ = port_factories.scan(jar, digest=checked.hexdigest())
        rows[slug] = dict(release_sha512=sha, **summarize(report, include_typed=include_typed))
    return dict(format=1, releases=rows)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lock", type=Path)
    parser.add_argument("--jars", type=Path, required=True, help="existing digest-named local archives")
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--expect", type=Path, help="exit nonzero if the legacy evidence snapshot differs")
    output.add_argument("--typed-evidence", action="store_true",
                        help="add a separate typed factory argument receipt without comparing a snapshot")
    args = parser.parse_args(argv)
    try:
        report = replay(json.loads(args.lock.read_bytes()), args.jars, include_typed=args.typed_evidence)
        print(json.dumps(report, indent=2, sort_keys=True))
        if args.expect:
            expected = json.loads(args.expect.read_bytes())
            if report != expected:
                prior = expected.get("releases", {}) if isinstance(expected, dict) else {}
                if not isinstance(prior, dict):
                    raise ValueError("invalid expected release index")
                changed = set(prior) | report["releases"].keys()
                differences = [k for k in sorted(changed) if prior.get(k) != report["releases"].get(k)]
                print("Factory evidence drift: " + (", ".join(differences) or "snapshot format"), file=sys.stderr)
                return 1
        return 0
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
