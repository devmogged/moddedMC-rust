"""Review packaged vegetation modifiers and their local feature references without generation."""

import argparse
import hashlib
import json
import sys
import zipfile
from pathlib import Path

from port_jar import Release, decode, identifier
from port_ores import configured_path, path_for

ROOT = "/neoforge/biome_modifier/"
STEP = "vegetal_decoration"
PLAIN = "neoforge:add_features"
FILTERED = "farmersdelight:add_features_by_filter"


def literal_id(value):
    if isinstance(value, str) and len(value) <= 256 and value.count(":") == 1:
        ns, path = value.split(":")
        return identifier(ns) and all(map(identifier, path.split("/")))
    return False


def selector(value):
    items = [value] if isinstance(value, str) else value
    return (isinstance(items, list) and 1 <= len(items) <= 128
            and all(isinstance(x, str) and literal_id(x.removeprefix("#")) for x in items))


def feature_ids(value):
    features = value["features"]
    if literal_id(features):
        return [features]
    # NeoForge's ordinary AddFeatures biome modifier uses a placed-feature
    # holder set; this source-only reader resolves direct IDs, not tags or
    # a custom modifier's possibly different codec.
    if (value["type"] == PLAIN and isinstance(features, list)
            and 1 <= len(features) <= 64 and all(literal_id(x) for x in features)
            and len(set(features)) == len(features)):
        return features
    return []


def modifier_model(value):
    common = {"type", "features", "step"}
    if (not isinstance(value, dict) or not common <= value.keys()
            or value["step"] != STEP or not feature_ids(value)):
        return None
    if value["type"] == PLAIN and value.keys() == common | {"biomes"} and selector(value["biomes"]):
        return {"biomes": value["biomes"]}
    options = value.keys() - common
    if (value["type"] != FILTERED or "allowed_biomes" not in options
            or not options <= {"allowed_biomes", "denied_biomes", "min_temperature", "max_temperature"}):
        return None
    if not all(selector(value[k]) for k in options if k.endswith("_biomes")):
        return None
    if not all(type(value[k]) in (int, float) for k in options if k.endswith("_temperature")):
        return None
    if ("min_temperature" in options and "max_temperature" in options
            and value["min_temperature"] > value["max_temperature"]):
        return None
    return {key: value[key] for key in sorted(options)}


def node(release, path):
    """Use the normalized archive index to check the raw bytes we fingerprint."""
    if path in release.issues or path not in release.data:
        raise ValueError("unavailable or ambiguous source")
    _, raw = release.data[path]
    value, normalized = decode(raw, path)
    if normalized != release.hashes.get(("data", path)):
        raise ValueError("source differs from archive index")
    return value, dict(path=path, sha256=hashlib.sha256(raw).hexdigest())


def feature_chain(release, ns, placed_id):
    placed_value, placed = node(release, path_for(ns, "placed_feature", placed_id))
    if (not isinstance(placed_value, dict) or placed_value.keys() != {"feature", "placement"}
            or not literal_id(placed_value["feature"])
            or not isinstance(steps := placed_value["placement"], list) or not 1 <= len(steps) <= 64
            or not all(isinstance(step, dict) and literal_id(step.get("type")) for step in steps)):
        raise ValueError("unrecognized placed feature source")
    configured, _ = configured_path(release, ns, placed_value["feature"])
    config_value, config = node(release, configured)
    if (not isinstance(config_value, dict) or config_value.keys() != {"type", "config"}
            or not literal_id(config_value["type"]) or not isinstance(config_value["config"], dict)):
        raise ValueError("unrecognized configured feature source")
    return dict(placed_id=placed_id, placed=placed, placement_types=[step["type"] for step in steps],
                configured_id=placed_value["feature"], configured=config,
                configured_type=config_value["type"])


def select(release):
    for path in sorted(release.data):
        ns, sep, tail = path.partition(ROOT)
        if not sep or ns == "minecraft" or not identifier(ns) or not tail.endswith(".json"):
            continue
        try:
            value, modifier = node(release, path)
            if (filter_fields := modifier_model(value)) is None:
                continue
            # Check every member first so a missing or foreign later member
            # cannot produce a partial receipt for the modifier.
            chains = [feature_chain(release, ns, key) for key in feature_ids(value)]
        except ValueError:
            continue
        for index, chain in enumerate(chains):
            row = dict(
                status="source_only", modifier=modifier, modifier_type=value["type"], step=value["step"],
                declarations=filter_fields, **chain,
                biome_membership="not_evaluated", generation_behavior="not_evaluated",
            )
            if isinstance(value["features"], list):
                # Preserve declaration order and the full original literal
                # list, with a zero-based index for each inspected chain.
                row.update(declared_features=list(value["features"]), feature_index=index)
            yield row


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    args = parser.parse_args(argv)
    try:
        release = Release(args.jar, normalize=False)
        print(json.dumps(dict(archive_sha256=release.sha256, sources=list(select(release))), sort_keys=True, indent=2))
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        parser.exit(2, f"{exc}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
