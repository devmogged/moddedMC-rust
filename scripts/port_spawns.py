"""Compile reviewed spawn predicates and a release's biome pools into a native module."""

import json
import re
from collections import Counter

from port_spawn_tag_sources import select as packaged_tag_sources
from port_jar import CONDITIONS, Release, changed_files, decode, write_files

CATEGORIES = {"monster", "creature", "ambient", "axolotls", "underground_water_creature",
              "water_creature", "water_ambient"}
LOCATIONS = {"unrestricted", "on_ground", "on_ground_default_mob", "in_water", "in_lava"}
FIELDS = {"location", "carrier_rules", "fluid_tag", "fluids", "below_sea_level", "no_sky", "full_water"}
ID = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
BIOME = re.compile(r"([^/]+)/worldgen/biome/(.+)\.json")
MODIFIER = re.compile(r"[^/]+/(forge|neoforge)/biome_modifier/.+\.json")


def resource(value):
    return isinstance(value, str) and ID.fullmatch(value)


def rules(path):
    profile, _ = decode(path.read_bytes(), path)
    if not isinstance(profile, dict) or not profile:
        raise ValueError("expected a nonempty map from mob ID to reviewed spawn rule")
    for mob, rule in profile.items():
        if (resource(mob) and isinstance(rule, dict) and set(rule) == {"from_release"}
                and rule["from_release"] is True):
            continue
        if (not resource(mob) or not isinstance(rule, dict) or rule.keys() - FIELDS
                or not isinstance(rule.get("location"), str) or rule["location"] not in LOCATIONS
                or type(rule.get("carrier_rules")) is not bool
                or any(type(rule.get(k, False)) is not bool for k in ("no_sky", "full_water"))
                or type(rule.get("below_sea_level", 0)) is not int
                or not 0 <= rule.get("below_sea_level", 0) <= 4096):
            raise ValueError(f"invalid spawn rule for {mob}")
        if "fluid_tag" in rule and (not resource(rule["fluid_tag"]) or "fluids" in rule):
            raise ValueError(f"expected one fluid selector for {mob}")
        if "fluids" in rule:
            ids = rule["fluids"]
            if (not isinstance(ids, list) or not ids or not all(map(resource, ids))
                    or len(ids) != len(set(ids))):
                raise ValueError(f"invalid fluid list for {mob}")
        if rule.get("full_water") and rule.get("fluid_tag") != "minecraft:water":
            raise ValueError(f"full_water needs the water tag for {mob}")
    return profile


def identical_pairs(pairs):
    # A release can repeat its biome music. Accept only byte-equivalent JSON values after normalization.
    result = {}
    for key, value in pairs:
        if key in result and json.dumps(result[key], sort_keys=True) != json.dumps(value, sort_keys=True):
            raise ValueError(f"conflicting biome key {key!r}")
        result[key] = value
    return result


def resolve(profile, analysis):
    selected = {}
    for mob, rule in profile.items():
        if rule.get("from_release"):
            if mob not in analysis["suggestions"]:
                reason = analysis["review"].get(mob, "no supported placement")
                raise ValueError(f"{mob}: {reason}")
            rule = analysis["suggestions"][mob]
        selected[mob] = rule
    return selected


def entries(release, categories):
    remaining = 100_000
    for name, (value, raw) in sorted(release.data.items()):
        if modifier := MODIFIER.fullmatch(name):
            if name in release.issues:
                raise ValueError(release.issues[name])
            if not isinstance(value, dict) or value.get("type") != modifier[1] + ":add_spawns":
                continue
            biomes, spawners = value.get("biomes"), value.get("spawners")
            if isinstance(biomes, str):
                biomes = [biomes]
            if isinstance(spawners, dict):
                spawners = [spawners]
            if not isinstance(spawners, list) or not spawners:
                raise ValueError(f"{name}: expected spawners")
            if not isinstance(biomes, list) or not biomes or not all(map(resource, biomes)):
                biomes = [None]
            remaining -= len(spawners) * len(biomes)
            if remaining < 0:
                raise ValueError(f"{name}: too many biome modifier entries")
            for entry in spawners:
                if not isinstance(entry, dict) or not resource(entry.get("type")):
                    raise ValueError(f"{name}: missing namespaced spawn type")
                for biome in biomes:
                    reason = ("biome tag or selector" if biome is None else
                              "modifier conditions or keys" if value.keys() != {"type", "biomes", "spawners"}
                              else None)
                    yield name, biome, categories.get(entry["type"], "unknown"), entry, reason
            continue
        match = BIOME.fullmatch(name)
        if not match:
            continue
        biome = ":".join(match.groups())
        if name in release.issues:
            if "duplicate key" not in release.issues[name]:
                raise ValueError(release.issues[name])
            value, _ = decode(raw, name, identical_pairs)
        if not isinstance(value, dict):
            raise ValueError(f"{name}: cannot read biome")
        spawners = value.get("spawners", {})
        costs = value.get("spawn_costs", {})
        if not isinstance(spawners, dict) or not isinstance(costs, dict):
            raise ValueError(f"{name}: invalid spawners or costs")
        for category, entries in spawners.items():
            if not isinstance(entries, list):
                raise ValueError(f"{name}: invalid spawn category {category}")
            for entry in entries:
                if not isinstance(entry, dict) or not resource(entry.get("type")):
                    raise ValueError(f"{name}: missing namespaced spawn type")
                reason = ("spawn cost" if entry["type"] in costs else
                          "biome conditions" if CONDITIONS.intersection(value) else None)
                yield name, biome, category, entry, reason


def extract(release, profile, categories=None):
    return checked(entries(release, categories or {}), profile)


def checked(records, profile):
    pools, unselected = {}, Counter()
    for name, biome, category, entry, unsupported in records:
        mob = entry["type"]
        if mob not in profile:
            unselected[category] += 1
            continue
        key = biome, category, mob
        if category not in CATEGORIES:
            raise ValueError(f"{name}: unsupported category {category} for {mob}")
        if unsupported:
            raise ValueError(f"{name}: unsupported {unsupported} for {mob}")
        if entry.keys() != {"type", "weight", "minCount", "maxCount"}:
            raise ValueError(f"{name}: unsupported spawn entry fields for {mob}")
        if key in pools:
            raise ValueError(f"{name}: unsupported duplicate spawn for {mob}")
        weight, low, high = (entry[k] for k in ("weight", "minCount", "maxCount"))
        if (not all(type(v) is int for v in (weight, low, high))
                or not 1 <= weight <= 2**31 - 1 or not 1 <= low <= high <= 1024):
            raise ValueError(f"{name}: invalid spawn bounds for {mob}")
        pools[key] = weight, low, high
    missing = profile.keys() - {mob for _, _, mob in pools}
    if missing:
        raise ValueError(f"no biome pool for selected mob {min(missing)}")
    return pools, unselected


def candidates(release, analysis):
    """Keep the source of every supported predicate even when its pool can't be generated."""
    if tag_sources := packaged_tag_sources(release):
        analysis["pool_tag_sources"] = tag_sources
    else:
        analysis.pop("pool_tag_sources", None)
    by_mob = {}
    pool_review = {}
    seen = set()
    try:
        for record in entries(release, analysis["categories"]):
            name, biome, category, entry, reason = record
            mob = entry["type"]
            by_mob.setdefault(mob, []).append(record)
            key = biome, category, mob
            if mob in analysis["placements"] or mob in analysis["categories"]:
                reasons = [
                    reason,
                    f"custom or unresolved category {category}" if category not in CATEGORIES else None,
                    "duplicate pool" if key in seen else None,
                    "spawn entry fields" if entry.keys() != {"type", "weight", "minCount", "maxCount"} else None,
                ]
                if blocked := [problem for problem in reasons if problem]:
                    pool_review.setdefault(mob, []).append(
                        dict(source=name, biome=biome, category=category, reasons=blocked))
            seen.add(key)
    except ValueError as error:
        analysis["unresolved"].append(dict(reason=str(error)))
        analysis["suggestions"].clear()
        return analysis
    analysis["pool_review"] = pool_review
    for mob in list(analysis["suggestions"]):
        rows = by_mob.get(mob, [])
        placement, = analysis["placements"][mob]
        placement["pools"] = {name: release.hashes["data", name] for name, *_ in rows}
        try:
            checked(rows, {mob: analysis["suggestions"][mob]})
        except ValueError as error:
            analysis["review"][mob] = str(error)
            del analysis["suggestions"][mob]
    return analysis


def variant(name):
    return "".join(part.capitalize() for part in name.split("_"))


def predicate(rule):
    conditions = []
    if rule.get("monster_dark"):
        conditions.append("world.monster_spawn_dark(spawn.position) == Some(true)")
    if "below_sea_level" in rule:
        depth = rule["below_sea_level"]
        bound = f"level.saturating_sub({depth})" if depth else "level"
        conditions.append(f"world.sea_level().is_some_and(|level| spawn.position.y < {bound})")
    if rule.get("no_sky"):
        conditions.append("!world.can_see_sky(spawn.position)")
    if "fluids" in rule:
        ids = " | ".join(map(json.dumps, rule["fluids"]))
        conditions.append(f"world.fluid_id(spawn.position).is_some_and(|id| matches!(id.as_str(), {ids}))")
    if "fluid_tag" in rule:
        tag = json.dumps(rule["fluid_tag"])
        conditions.append("world.fluid_id(spawn.position).is_some_and(|id| "
                          f'moddedmc_api::tags::require().is_ok_and(|tags| tags.contains("fluid", {tag}, &id)))')
    if rule.get("full_water"):
        conditions.append("moddedmc_api::fluid_world::require_geometry().ok()"
                          ".and_then(|g| g.heights(world, spawn.position)).is_some_and(|h| h.own >= 8.0 / 9.0)")
    if "one_in" in rule:
        conditions.append(f"world.random_int({rule['one_in']}) == Some(0)")
    if rule.get("coin"):
        conditions.append("world.random_int(2) == Some(1)")
    return "\n            && ".join(conditions) or "true"


def module(pools, profile):
    selected = list(profile.values())
    needs = ["    mobs::require()?.require_extension(mobs::MobsExtension::NaturalSpawns)?;"]
    if any(r.get("monster_dark") for r in selected):
        needs.append("    content.require_extension(content::WorldExtension::MonsterSpawnDark)?;")
    if any("one_in" in r or "coin" in r for r in selected):
        needs.append("    content.require_extension(content::WorldExtension::Random)?;")
    if any("fluids" in r or "fluid_tag" in r for r in selected):
        needs.append("    content.require_extension(content::WorldExtension::FluidId)?;")
    if any(r.get("no_sky") for r in selected):
        needs.append("    content.require_extension(content::WorldExtension::Surface)?;")
    if any("fluid_tag" in r for r in selected):
        needs.append("    moddedmc_api::tags::require()?;")
    if any(r.get("full_water") for r in selected):
        needs.append("    moddedmc_api::fluid_world::require_geometry()?;")
    rows = []
    for (biome, category, mob), (weight, low, high) in sorted(pools.items()):
        rule = profile[mob]
        rows.append(f'''    Spawn {{
        kind: "{mob}",
        biomes: "{biome}",
        category: SpawnCategory::{variant(category)},
        weight: {weight},
        min_count: {low},
        max_count: {high},
        location: SpawnLocation::{variant(rule["location"])},
        carrier_rules: {str(rule["carrier_rules"]).lower()},
    }},''')
    cases = [f'        "{mob}" => {predicate(rule)},' for mob, rule in sorted(profile.items())]
    world = "world" if any("world" in predicate(r) for r in selected) else "_world"
    content = "content" if any("content.require" in r for r in needs) else "_content"
    return ('''// Generated by scripts/port_native.py from biome tables and reviewed spawn rules.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, content,
    mobs::{self, Spawn, SpawnCategory, SpawnLocation},
};

pub(crate) const SPAWNS: &[Spawn<'static>] = &[
''' + "\n".join(rows) + '''
];

pub(crate) fn require(''' + content + ''': content::Content) -> Result<(), InterfaceUnavailable> {
''' + "\n".join(needs) + '''
    Ok(())
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    rule: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for spawn in SPAWNS {
        mobs.add_spawn(registry, spawn, rule)?;
    }
    Ok(())
}

#[rustfmt::skip]
pub(crate) fn allows(''' + world + ''': content::World<'_>, spawn: &mobs::SpawnCheck<'_>) -> bool {
    match spawn.kind {
''' + "\n".join(cases) + '''
        _ => false,
    }
}
''').encode()


def scan(path, profile):
    if profile is not None and not any(rule.get("from_release") for rule in profile.values()):
        release = Release(path, normalize=False)
        if not any(MODIFIER.fullmatch(name) for name in release.data):
            return release, {"categories": {}}
    import port_placements
    release, result = port_placements.scan(path)
    return release, candidates(release, result)


def run(args):
    selected = None if args.spawns is True else rules(args.spawns)
    release, analysis = scan(args.jar, selected)
    if selected is None:
        if args.json:
            print(json.dumps(dict(analysis, sha256=release.sha256), indent=2, sort_keys=True))
        else:
            print(f"{len(analysis['suggestions'])} species with a supported placement and biome pool, "
                  f"{len(analysis['review'])} for review, {len(analysis['unresolved'])} unresolved events or files.")
            if tag_sources := analysis.get("pool_tag_sources"):
                print(f"{len(tag_sources)} packaged biome-tag modifiers for source review only; use --json for receipts.")
            for mob, rule in sorted(analysis["suggestions"].items()):
                print(f"  {mob} {rule}")
        return 0
    profile = resolve(selected, analysis)
    pools, other = extract(release, profile, analysis["categories"])
    if args.json:
        print(json.dumps({"sha256": release.sha256, "rules": profile, "unselected": other,
                          "pools": [{"biome": key[0], "category": key[1], "mob": key[2],
                                     "weight": row[0], "min": row[1], "max": row[2]}
                                    for key, row in pools.items()]}, indent=2, sort_keys=True))
    else:
        print(f"{len(profile)} reviewed species, {len(pools)} biome entries, "
              f"{sum(other.values())} entries outside the selection. AI and spawn side effects need review.")
    if not (args.write or args.check):
        return 0
    if not (args.port / "Cargo.toml").is_file():
        raise ValueError("expected an existing Rust port with Cargo.toml")
    path = args.port / "src/release_spawns.rs"
    previous = {}
    if args.against:
        prior = rules(args.against_spawns) if args.against_spawns else selected
        before, report = scan(args.against, prior)
        previous_profile = resolve(prior, report)
        old, _ = extract(before, previous_profile, report["categories"])
        if retired := old.keys() - pools.keys():
            raise ValueError(f"refusing to retire spawn {min(retired)}")
        previous[path] = module(old, previous_profile)
    changes = changed_files({path: module(pools, profile)}, previous, args.write)
    if args.check:
        return int(bool(changes))
    write_files(changes)
    return 0
