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


def modifier_model(value):
    common = {"type", "features", "step"}
    if (not isinstance(value, dict) or not common <= value.keys()
            or value["step"] != STEP or not literal_id(value["features"])):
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


def select(release):
    for path in sorted(release.data):
        ns, sep, tail = path.partition(ROOT)
        if not sep or ns == "minecraft" or not identifier(ns) or not tail.endswith(".json"):
            continue
        try:
            value, modifier = node(release, path)
            if (filter_fields := modifier_model(value)) is None:
                continue
            placed_value, placed = node(release, path_for(ns, "placed_feature", value["features"]))
            if (not isinstance(placed_value, dict) or placed_value.keys() != {"feature", "placement"}
                    or not literal_id(placed_value["feature"])
                    or not isinstance(steps := placed_value["placement"], list) or not 1 <= len(steps) <= 64
                    or not all(isinstance(step, dict) and literal_id(step.get("type")) for step in steps)):
                continue
            configured, _ = configured_path(release, ns, placed_value["feature"])
            config_value, config = node(release, configured)
            if (not isinstance(config_value, dict) or config_value.keys() != {"type", "config"}
                    or not literal_id(config_value["type"]) or not isinstance(config_value["config"], dict)):
                continue
        except ValueError:
            continue
        yield dict(
            status="source_only", modifier=modifier, modifier_type=value["type"], step=value["step"],
            declarations=filter_fields, placed_id=value["features"], placed=placed,
            placement_types=[step["type"] for step in steps], configured_id=placed_value["feature"],
            configured=config, configured_type=config_value["type"],
            biome_membership="not_evaluated", generation_behavior="not_evaluated",
        )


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
