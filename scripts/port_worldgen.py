"""Discover placed feature outputs and compare natural samples across a server restart."""

import re

import port_patches
import port_probe
import port_trial
from port_crafting import item
from port_jar import Release
from port_ores import configured_path, fields, read
from port_patches import state_key

PROBE = "port-worldgen-probe"


def outputs(value):
    fields(value, "type", "config")
    kind, config = value["type"], value["config"]
    if kind in port_patches.KINDS:
        return sorted(port_patches.translate(value)[1])
    if kind in ("minecraft:ore", "minecraft:scattered_ore", "minecraft:replace_single_block"):
        targets = config.get("targets") if isinstance(config, dict) else None
        if not isinstance(targets, list) or not 1 <= len(targets) <= 64:
            raise ValueError("expected 1 to 64 replacement targets")
        states = set()
        for target in targets:
            fields(target, "target", "state")
            states.add(state_key(target["state"]))
        return sorted(states)
    if kind == "minecraft:simple_block":
        fields(config, "to_place")
        provider = config["to_place"]
        fields(provider, "type", "state")
        if provider["type"] == "minecraft:simple_state_provider":
            return [state_key(provider["state"])]
    raise ValueError(f"review output of {kind!r}")


def inventory(release):
    """Report possible outputs only. Filters, biome membership and frequency are independent."""
    rows = {}
    for path in sorted(release.data):
        ns, _, name = path.partition("/worldgen/placed_feature/")
        if not name:
            continue
        key = f"{ns}:{name[:-5]}"
        row = rows[key] = dict(placed=path)
        try:
            root = read(release, path)
            fields(root, "feature", "placement")
            if not isinstance(root["placement"], list) or not all(isinstance(p, dict) for p in root["placement"]):
                raise ValueError("invalid placement modifiers")
            row["steps"] = [item(p.get("type")) for p in root["placement"]]
            feature = root["feature"]
            if isinstance(feature, str):
                row["configured"], _ = configured_path(release, ns, feature)
                feature = read(release, row["configured"])
            else:
                row["configured"] = "inline"
            row["states"] = outputs(feature)
            row["type"] = feature["type"]
        except ValueError as error:
            row["review"] = str(error)
    return rows


def samples(args):
    if not 1 <= len(args.sample) <= 16:
        raise ValueError("supply 1 to 16 feature samples")
    seed = getattr(args, "worldgen_seed", port_trial.DEFAULT_SEED)
    if not -(2**63) <= seed < 2**63:
        raise ValueError("expected a signed 64-bit seed")
    dimension = item(args.dimension if args.dimension is not None else "minecraft:overworld")
    result = []
    for key, x, y, z in args.sample:
        x, y, z = int(x), int(y), int(z)
        if not (-29999984 <= x < 29999984 - 31 and -29999984 <= z < 29999984 - 31 and -32768 <= y <= 32736):
            raise ValueError("sample coordinates out of range")
        query = dict(id=item(key), dimension=dimension, seed=seed, origin=[x, y, z])
        if query in result:
            raise ValueError(f"duplicate sample for {key}")
        result.append(query)
    return result


def prepare(entries, directory, packages, requested):
    if any("against" in e for e in entries):
        raise ValueError("--verify-worldgen takes the current release only, omit against")
    reports, queries, found, lines = [], [], set(), []
    indexed = ((Release(e["jar"], normalize=False), None) for e in entries)
    for report, release, _ in port_probe.stage_releases(entries, directory, packages, PROBE, indexed):
        features = inventory(release)
        if overlap := found & features.keys():
            raise ValueError(f"multiple releases define {min(overlap)}")
        checks = []
        for query in requested:
            key = query["id"]
            if key not in features:
                continue
            feature = features[key]
            if "review" in feature:
                raise ValueError(f"{key}: {feature['review']}")
            found.add(key)
            checks.append(dict(query, **feature))
            lines.append("\t".join([*map(str, query["origin"]), *feature["states"]]) + "\n")
        reports.append(dict(report, checks=checks, review=[]))
        queries.extend(checks)
    if missing := {q["id"] for q in requested} - found:
        raise ValueError(f"missing placed feature {min(missing)}")
    port_probe.build_probe(directory, PROBE, "worldgen", [queries[0]["dimension"] + "\n", *lines], b'sha2 = "0.10"\n')
    return reports, queries


def commands(queries, _support, *, packages=()):
    dim = queries[0]["dimension"]
    setup = ["cmd gamerule minecraft:spawn_mobs false", "cmd gamerule minecraft:random_tick_speed 0"]
    for x, y, z in sorted({tuple(q["origin"]) for q in queries}):
        setup.append(f"cmd execute in {dim} run forceload add {x} {z} {x+31} {z+31}")
        chunks = [f"if loaded {a*16} {y} {b*16}" for a in range(x//16, (x+31)//16+1)
                  for b in range(z//16, (z+31)//16+1)]
        setup.append(f"await-cmd 60 ^Test passed && execute in {dim} " + " ".join(chunks))
    markers = " && ".join(rf"^port_worldgen {i}\s" for i in range(len(queries)))
    check = [*setup, f"cmd execute in {dim} run port_check_worldgen", f"await-all 30 {markers}"]
    ready = r"moddedmc: registered command /port_check_worldgen\s"
    if packages:
        loaded = port_probe.loaded_packages([*packages, *(path.stem for path in _support)])
        cold_ready = f"await-all 30 {loaded} && {ready}"
    else:
        # Preserve the standalone recipe helper's existing callers. Actual
        # verification below always provides its staged target packages.
        cold_ready = f"await 30 {ready}"
    return [*check, "cmd save-all flush", "await 30 Saved the game", "stop", "start",
            cold_ready, *check,
            r"reject-log (?i)ordering cycle|skipping (?:configured|placed) feature|panicked|failed to register"]


def apply_results(log, queries):
    replies = re.findall(r"(?m)^  ok: port_worldgen (\d+) (.+)$", log)
    if len(replies) != len(queries) * 2:
        raise ValueError("incomplete worldgen probe")
    for index, (number, value) in enumerate(replies):
        i = index % len(queries)
        if number != str(i) or not re.fullmatch(r"\d+ [0-9a-f]{64}(?: -?\d+ -?\d+ -?\d+)?", value):
            raise ValueError(f"invalid worldgen probe response for {queries[i]['id']}: {value[:120]}")
        count, digest, *first = value.split()
        if (int(count) > 32768 or bool(int(count)) != bool(first)
                or any(not lo <= int(v) < lo + 32 for lo, v in zip(queries[i]["origin"], first))):
            raise ValueError("invalid worldgen sample count")
        queries[i]["before" if index < len(queries) else "after"] = dict(
            count=int(count), sha256=digest, first=list(map(int, first)))
    for q in queries:
        q["status"] = ("changed after reload" if q["before"] != q["after"] else
                       "persisted" if q["before"]["count"] else "no sample")


def verify(entries, args):
    requested = samples(args)
    staged_packages = ()

    def prepare_probe(e, d, p, _):
        nonlocal staged_packages
        reports, queries = prepare(e, d, p, requested)
        staged_packages = tuple(report["package"] for report in reports)
        return reports, queries

    def restart_steps(queries, support):
        if not staged_packages:
            raise ValueError("worldgen probe lacks staged target packages")
        return commands(queries, support, packages=staged_packages)

    return port_probe.run("worldgen", PROBE, entries, args,
                          prepare_probe, apply_results,
                          {"persisted", "review"}, steps=restart_steps, reject_native_stop_errors=True)
