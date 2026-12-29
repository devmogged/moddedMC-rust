"""Turn the supported part of a release into a standalone, testable native crate."""

import hashlib
import json
from collections import defaultdict
from copy import copy
from dataclasses import dataclass, field
from pathlib import Path
from types import SimpleNamespace

import port_batch
import port_catalog
import port_crafting
import port_creatures
import port_crops
import port_depot
import port_entity_bindings
import port_filter_probe
import port_filters
import port_item_maps
import port_item_probe
import port_jar
import port_materials
import port_native
import port_probe
import port_recipe_choices
import port_recipe_probe as matcher
import port_recipes
import port_tags
import port_unlocks
from port_conditions import bind, predicate
from port_processing import stack_limits


@dataclass
class Trial:
    packages: list
    resources: dict
    checks: dict
    catalog: list | None = None
    native_pins: dict = field(default_factory=dict)


@dataclass
class Selection:
    resources: dict
    queries: dict
    steps: list
    files: dict


def identity(entry, release):
    metadata = {"fabric.mod.json", "META-INF/neoforge.mods.toml", "META-INF/mods.toml"}
    if any(path in metadata for _, path in release.hashes):
        return {"mods": sorted(port_probe.java_ids(entry["jar"], hashes=release.hashes))}
    return {"namespaces": sorted({p.split("/")[0] for p in release.data} - {"minecraft", "c", "forge"})}


def package_id(entry, source):
    """The manifest is a name hint only. Never follow its port path for writes."""
    if "port" in entry:
        name = Path(entry["port"].replace("\\", "/")).name
        if not name:
            raise ValueError("expected a nonempty port name")
        if name.startswith("generated-"):
            return name
    else:
        ids = source.get("mods", source.get("namespaces"))
        if len(ids) != 1:
            raise ValueError("provide a manifest with an explicit port name for this archive")
        name = ids[0]
    # Never overwrite a shipping crate's library in the shared Cargo target.
    return "generated-" + name


def modules(port, release, declarations, review, *, block_fuels=False):
    items, item_skips = declarations["items"]
    blocks, block_skips = declarations["blocks"]
    crops, crop_skips = declarations.get("crops", ({}, {}))
    mobs = declarations.get("creatures")
    eggs = port_creatures.eggs(declarations)
    if conflict := items.keys() & blocks.keys():
        raise ValueError(f"both an item and a block item claim {min(conflict)}")
    if conflict := eggs & (items.keys() | blocks.keys()):
        raise ValueError(f"duplicate egg item {min(conflict)}")
    if items or blocks or mobs:
        rare = bool(mobs and any(s.get("egg", {}).get("rarity", "common") != "common" for s in mobs.species.values()))
        files = port_native.crate(port, f"Generated registrations for {port.name}",
                                  blocks=bool(blocks), with_items=bool(items), entities=bool(mobs), egg_defaults=rare,
                                  block_fuels=block_fuels)
    else:
        files = port_jar.scaffold(port)
    if crops:
        files.update(port_crops.outputs(port, release, crops, items))
    review.extend(dict(kind="crop", path=k, reason=v) for k, v in crop_skips.items())
    if mobs:
        review.extend(mobs.review)
    for kind, supported, skipped in (("item", items, item_skips), ("block", blocks, block_skips)):
        for key, reason in skipped.items():
            if kind != "item" or (key not in blocks and key not in eggs):
                review.append(dict(kind=kind, path=key, reason=reason))
        if supported:
            files.update(port_native.outputs(port, release, supported, kind == "block"))
    return files


class MissingRegistration(ValueError):
    def __init__(self, key):
        self.key = key
        super().__init__(f"requires registered items from {key.split(':')[0]}")


def require_item(key, registered, dependencies):
    if key.startswith("#"):
        return  # Membership must be resolved by the running server.
    namespace = key.split(":")[0]
    if namespace == "minecraft":
        if stack_limits() and key not in stack_limits():
            raise ValueError(f"unknown vanilla item {key}")
    elif key not in registered and namespace not in dependencies:
        raise MissingRegistration(key)


def validate_fields(value):
    # Don't discard an unfamiliar loader flag, predicate or recipe finisher.
    keys = {"type", "category", "group"}
    kind = value["type"]
    if kind == "minecraft:crafting_shaped":
        keys.update({"pattern", "key", "result", "show_notification"})
    elif kind == "minecraft:crafting_shapeless":
        keys.update({"ingredients", "result"})
        if value.get("show_notification") is True:
            keys.add("show_notification")
    elif kind == "minecraft:stonecutting":
        keys.update({"ingredient", "result"})
    elif kind == "minecraft:smithing_transform":
        keys.update({"base", "template", "addition", "result"})
    elif kind in port_recipes.STATIONS:
        keys.update({"ingredient", "result", "cookingtime", "experience"})
    if unknown := value.keys() - keys:
        raise ValueError(f"review recipe field {min(unknown)!r}")


def fixed_recipe(path, value, registered, dependencies):
    fields = matcher.query(path, value)
    require_item(fields[2], registered, dependencies)
    for cell in fields[6:]:
        for key in cell.split(","):
            if key:
                require_item(key, registered, dependencies)
    return fields


def merge_tag(path, value, resources):
    old = port_jar.decode(resources[path], path)[0]
    additions = port_jar.extend_tag(path, value, old)
    return (json.dumps({"values": old["values"] + additions}, indent=2) + "\n").encode()


def select(release, registered, dependencies, resources, review, excluded, *,
           crops=(), native=False, provider_tags=frozenset()):
    """Validate each resource separately. Preserve complete ingredient alternatives."""
    by_type = {t: f for f, kinds in port_recipes.FAMILIES.items() for t in kinds}
    groups, queries = defaultdict(list), {}
    recipe_unions = {}
    reserved_tags = release.data.keys() | provider_tags
    for row, _ in port_jar.plan(release, None, None, sorted(release.data), set(by_type)):
        path = row["path"]
        value, raw = release.data[path]
        kind = path.split("/")[1]
        if path in (port_item_maps.COMPOST, port_item_maps.FUEL):
            continue  # Compiled against the actual generated items and blocks.
        if port_unlocks.recipe_unlock(path, value):
            continue  # Resolve rewards only after machine and crafting recipes are selected.
        if kind == "loot_table" and path in resources:
            continue  # Already checked by the block importer.
        try:
            if path in excluded:
                raise ValueError(excluded[path])
            if row["status"] != "add":
                raise ValueError(row["status"])
            if kind == "tags" and path.split("/")[2] in {"block", "item"}:
                if not value["values"]:
                    raise ValueError("empty tag")
                for member in value["values"]:
                    key, required = port_jar.tag_member(member)
                    block = path.split("/")[2] == "block"
                    if required and not (block and (key.startswith("minecraft:") or key in crops)):
                        require_item(key, registered, dependencies)
                resources[path] = merge_tag(path, value, resources) if path in resources else raw
            elif kind == "recipe":
                serializer = value["type"]
                if serializer.startswith("minecraft:"):
                    validate_fields(value)
                if serializer.startswith("create:"):
                    if "create" not in dependencies:
                        raise ValueError("requires create.mmc")
                    groups[by_type[serializer]].append(path)
                elif serializer in {port_recipes.POT, port_recipes.BOARD}:
                    if "farmersdelight" not in dependencies:
                        raise ValueError("requires farmersdelight.mmc")
                    groups[by_type[serializer]].append(path)
                elif serializer == "minecraft:campfire_cooking":
                    require_item(port_crafting.simple_result(value)[0], registered, dependencies)
                    for key in matcher.alternatives(value.get("ingredient")).split(","):
                        require_item(key, registered, dependencies)
                    groups["cook"].append(path)
                else:
                    fields = fixed_recipe(path, value, registered, dependencies)
                    if not native:
                        target, unions = port_recipe_choices.lower(path, value)
                        if collision := unions.keys() & reserved_tags:
                            raise ValueError(f"generated recipe tag collides with {min(collision)}")
                        if rejected := unions.keys() & excluded.keys():
                            raise ValueError(f"live recipe tag check failed for {min(rejected)}")
                        if target is not value:
                            raw = (json.dumps(target, indent=2) + "\n").encode()
                        if unions:
                            resources.update(unions)
                            recipe_unions[path] = sorted(unions)
                    queries[path] = fields
                    resources[path] = raw
            else:
                raise ValueError("no native check")
        except ValueError as error:
            issue = dict(kind=port_batch.family(path, value), path=path, reason=str(error)[:512])
            if isinstance(error, MissingRegistration):
                issue["missing_item"] = error.key
            review.append(issue)
    return groups, queries, recipe_unions


def runtime_checks(port, dependencies, release, resources, groups, review, check_item=None):
    """Generate real machine and campfire interactions where a read-only query can't verify behavior."""
    steps, cases = [], []
    for family in port_recipes.FAMILIES:
        if family not in groups:
            continue
        body, checked, omitted, _ = port_recipes.family_cases(port, dependencies, release, family, groups[family],
                                                              check_item=check_item)
        review.extend(dict(row, kind=family) for row in omitted)
        if checked:
            if family != "depot":
                steps.append(body)
            cases.extend(checked)
            for case in checked:
                # Station checks read the original recipe. Never replace the
                # normalized recipe bytes already chosen for this package.
                resources.setdefault(case["path"], release.data[case["path"]][1])
    return steps, cases


def samples(queries, review, *, all_stations=False):
    """Give every matcher path a station case or a reason it has none."""
    counts = defaultdict(int)
    groups = defaultdict(list)
    sample = not all_stations and len(queries) > 16
    for path, fields in queries.items():
        kind = fields[0]
        family = next((f for f, kinds in port_recipes.FAMILIES.items() if kind in kinds), None)
        if not family:
            review.append(dict(path=path, kind=kind, reason="no station driver"))
            continue
        if sample and counts[kind] >= 2:
            review.append(dict(path=path, kind=kind, reason="sample limit, rerun with --all-stations"))
            continue
        groups[family].append(path)
        counts[kind] += 1
    return groups


def probes(directory, resources, queries, report, dependencies=(), *, mixed_repeats=False):
    checks, packages = {}, []
    if report.get("items"):
        report["item_checks"] = port_item_probe.build(directory, report["items"])
        checks["items"] = report["item_checks"]
        packages.append(port_item_probe.PROBE)
    tags = {p: (port_jar.decode(raw, p)[0], raw) for p, raw in resources.items() if p.split("/")[1] == "tags"}
    source = SimpleNamespace(data=tags, issues={})
    if queries:
        rows = []
        recipe_checks = []
        size = 0
        report["ingredient_review"] = []
        for path, fields in queries.items():
            union_options = {
                frozenset(port_jar.tag_member(item)[0] for item in tags[tag][0]["values"])
                for tag in report.get("recipe_unions", {}).get(path, ())
            }
            for row, variation in matcher.witnesses(
                    fields, source, path, report["ingredient_review"], live_tags=True,
                    union_options=union_options, mixed_repeats=mixed_repeats and bool(tags)):
                size += sum(len(field) + 1 for field in row)
                if len(rows) >= 50_000 or size > 16 << 20:
                    raise ValueError("more than 50000 recipe queries or 16 MiB of inputs")
                rows.append("\t".join(row) + "\n")
                recipe_checks.append(dict(path=path, id=row[1], inputs=row[6:], output=row[2],
                                          count=int(row[3]), type=row[0], variation=variation,
                                          ticks=int(row[4]), experience=float(row[5])))
        port_probe.build_probe(directory, matcher.PROBE, "recipes", rows, b'fastnbt = "2.6.3"\n')
        packages.append(matcher.PROBE)
        report["recipes"] = recipe_checks
        checks["recipes"] = [[c] for c in recipe_checks]
    if tags:
        tag_checks, review = port_tags.collect(source, sorted(tags), 250_000)
        if review:
            raise ValueError(f"uncheckable generated tag {review[0]['path']}")
        report["tags"] = tag_checks
        checks["tags"] = port_tags.build(directory, tag_checks)
        packages.append(port_tags.PROBE)
    if report.get("filters"):
        groups = {c["path"]: [c] for c in report["filters"]}
        checks["filters"] = port_filter_probe.build(directory, groups)
        packages.append(port_filter_probe.PROBE)
    if report.get("materials"):
        port_materials.reconcile(report["materials"], source, dependencies)
        checks["materials"] = port_materials.build(directory, report["materials"])
        packages.append(port_materials.PROBE)
    return packages, checks


def scenario(packages, items, blocks, checks, steps, creatures=None):
    # All startup assertions share one cursor. A second expect can no longer see an earlier log line.
    prefix = ["mods " + " ".join(f"target/mods/{name}.mmc" for name in packages), "start"]
    loaded = [rf"moddedmc: loaded {name}\s" for name in packages]
    commands = []
    for kind, queries in checks.items():
        loaded.append(rf"moddedmc: registered command /port_check_{kind}\s")
        commands.extend(port_materials.commands(queries) if kind == "materials" else port_probe.commands(kind, len(queries)))
    if steps:
        commands.extend(port_crafting.opening(packages)[2:])
        commands.extend("".join(steps).splitlines())
        # Remove campfire drops before the next player can pick them up.
        commands.extend(["cmd kill @e[type=minecraft:item,x=0,y=151,z=0,dx=15,dy=4,dz=15]", "bot quit"])
    if items or blocks:
        native = port_native.scenario(packages, items, eat=True, extra_blocks=blocks).decode().splitlines()[2:]
        if native[0].startswith("expect-all "):
            loaded.append(native.pop(0).removeprefix("expect-all "))
        commands.extend(native)
    else:
        commands.append("stop")
    if creatures:
        # Reuse the live world, after player and inventory checks have finished.
        spawns = port_entity_bindings.scenario(packages[0], creatures).decode().splitlines()
        commands[-1:] = spawns[2:]
    return ("\n".join([*prefix, "await-all 30 " + " && ".join(loaded), *commands]) + "\n").encode()


def for_pack(release, source, package, dependencies, siblings=None):
    # Each isolation retry needs the original conditions and normalized inputs.
    view = copy(release)
    view.issues = release.issues.copy()
    view.data = release.data.copy()
    view.converted = release.converted.copy()
    aliases = {key: package for key in source.get("mods", [])}
    active = {"minecraft", package, *dependencies}
    if siblings:
        aliases.update(siblings.aliases)
        active.update(siblings.packages)
    decisions = port_recipes.resolve_conditions(view, view.data, active, release.basin_bucket, aliases=aliases)
    for name, decision in decisions.items():
        if not decision["active"]:
            del view.data[name]
    return view, aliases, decisions


def installed_name(entry):
    # An archive's own metadata must never choose native code to execute.
    if "port" not in entry:
        raise ValueError("--verify-installed requires an explicit port for each release in a trusted manifest")
    name = Path(entry["port"].replace("\\", "/")).name
    if not port_jar.identifier(name) or not name[0].isalpha() or len(name) > 63 or "." in name:
        raise ValueError(f"invalid installed package name {name!r}")
    return name


def prepare(directory, pair, source, package, dependencies, excluded, *, native=None, siblings=None,
            all_stations=False, catalog=False):
    entry, release, declarations, updates = pair
    port = directory / ("references" if native else "crates") / package
    items, blocks = declarations["items"][0], declarations["blocks"][0]
    for spec in blocks.values():
        if proof := spec.get("provider_properties"):
            provider = proof["provider"]
            if provider not in dependencies or dependencies[provider].sha256 != proof["native_sha256"]:
                raise ValueError(f"{provider}: staged native package disagrees with the block-provider receipt")
    review = []
    maps = port_item_maps.collect(release, items, blocks, review)
    # A joint trial can be retried with fewer members. Leave the original declarations intact.
    if maps["item_fuels"]:
        items = items.copy()
        for key, ticks in maps["item_fuels"].items():
            spec = items[key]
            components = {**spec["components"], "minecraft:cooking_fuel": {"burn_time": ticks}}
            items[key] = dict(spec, components=components)
        declarations = dict(declarations, items=(items, declarations["items"][1]))
    files = modules(port, release, declarations, review, block_fuels=bool(maps["block_fuels"]))
    if {matcher.PROBE, port_tags.PROBE, port_filter_probe.PROBE, port_materials.PROBE,
            port_item_probe.PROBE} & dependencies.keys():
        raise ValueError("dependency conflicts with a verifier")
    original = release
    release, aliases, decisions = for_pack(original, source, package, dependencies, siblings)
    if excluded:
        release.issues.update(excluded)
    data = port / "resources/data"
    resources = {p.relative_to(data).as_posix(): raw for p, raw in files.items() if p.is_relative_to(data)}
    # An installed port can provide items through custom constructors that cannot
    # be emitted for standalone trials. The real inventory and recipe checks decide.
    mobs = declarations.get("creatures")
    registered = items.keys() | blocks.keys() | port_creatures.eggs(declarations)
    if siblings:
        registered.update(siblings.registered)
    providers = set(dependencies)
    if native:
        providers.update(source.get("mods", ()))
    crops = declarations.get("crops", ({}, {}))[0]
    provider_tags = {p for dep in dependencies.values() for p in dep.data if "/tags/item/" in p}
    if siblings:
        provider_tags.update(siblings.tag_paths)
    groups, queries, recipe_unions = select(release, registered, providers, resources, review, excluded or {},
                                            crops=crops, native=native is not None, provider_tags=provider_tags)
    # Resolve examples from the actual selected tag files, never from an unrelated port.
    port_jar.write_files({data / p: raw for p, raw in resources.items() if p.split("/")[1] == "tags"})

    def check_item(key):
        require_item(key, registered, providers)

    if mobs and mobs.species:
        mobs = mobs.available(check_item, review)
        if not native:
            files.update(mobs.files(port))
    steps, cases = runtime_checks(port, dependencies, release, resources, groups, review, check_item)
    unlocks = port_unlocks.collect(port, release, dependencies, resources, review, check_item, decisions)
    java = [p for kind, p in release.hashes if kind in {"class", "mixin", "nested"} or p.endswith(".java")]
    other_data = [p for kind, p in release.hashes
                  if kind == "other" and (p.startswith("data/") or "/data/" in p)]
    report = dict(entry, package=package, source=source, sha256=release.sha256, changes=updates,
                  dependencies={k: dep.sha256 for k, dep in dependencies.items()},
                  conditions=decisions, basin_bucket=release.basin_bucket, items=items, blocks=blocks,
                  cases=cases, unlocks=unlocks, review=review, java=sorted(java),
                  other_data=sorted(other_data), resources=sorted(resources),
                  active_data=len(release.data), unselected=sorted(release.data.keys() - resources.keys()))
    if crops:
        report["crops"] = crops
    if recipe_unions:
        report["recipe_unions"] = recipe_unions
    if any(maps.values()):
        report["item_maps"] = maps
    if blocks:
        report["materials"] = port_materials.collect(original, blocks)
    if native:
        report["installed"] = dict(package=package, sha256=native.sha256)
    if mobs and mobs.species:
        report.update(creatures=mobs.species, creature_goals=mobs.goals, creature_sounds=mobs.sounds)
    if not (items or blocks or queries or cases or report.get("creatures")):
        # Passing an add-on's auxiliary tags says nothing about its missing recipes.
        if not resources or any(p.split("/")[1] == "recipe" for p in original.data):
            return report, None
    tested = [p for p in resources if p.split("/")[1] == "recipe"]
    report["identical_in_dependencies"] = port_recipes.identical_recipes(release, tested, dependencies)
    if native:
        # A duplicate from a dependency could otherwise satisfy every station test
        # even if this port stopped shipping its own recipe.
        report["unpackaged"] = sorted(set(tested) - native.data.keys())
        report["reward_errors"] = []
        for case in unlocks:
            value = native.data.get(case["path"], (None,))[0]
            if not isinstance(value, dict) or value.get("rewards") != {"recipes": case["recipes"]}:
                report["reward_errors"].append(case["path"])
        report["filters"] = [dict(path=p, expected=True) for p in tested]
        report["filters"].extend(dict(path=p, expected=False) for p, decision in decisions.items()
                                 if not decision["active"] and p in native.data)
    else:
        guarded = {p: bind(predicate(decisions[p]["conditions"]), aliases) for p in tested if p in decisions}
        if guarded:
            files[port / port_filters.OUTPUT] = port_filters.module(guarded)
        register_maps = bool(maps["compost"] or maps["block_fuels"])
        if register_maps:
            files[port / port_item_maps.OUTPUT] = port_item_maps.module(maps)
        if guarded or report.get("creatures") or register_maps or crops:
            files[port / "src/lib.rs"] = port_native.library(
                items, blocks, filters=bool(guarded), entities=bool(report.get("creatures")), maps=register_maps,
                crops=bool(crops),
                eggs=bool(mobs and mobs.rules.get("egg")),
                goals=mobs.rules["goal"] if mobs else None, sounds=bool(mobs and mobs.sounds))
        if catalog:
            files.update(port_catalog.files(port, report))
        files.update({data / p: raw for p, raw in resources.items()})
        report["generated"] = {p.relative_to(port).as_posix(): hashlib.sha256(raw).hexdigest()
                               for p, raw in files.items()}
    sample_review = []
    chosen = samples(queries, sample_review, all_stations=all_stations)
    station_steps, examples = runtime_checks(port, dependencies, release, resources, chosen, sample_review)
    report.update(examples=examples, sample_review=sample_review)
    # Batch machines only across multiple releases. A single saved project's
    # gameplay script must be identical in isolated and joint trials.
    if not siblings or len(siblings.packages) == 1:
        station_steps.extend(steps)
    if crops:
        station_steps.append("\n".join(port_crops.steps(crops)) + "\n")
    if "item_maps" in report:
        station_steps.append("\n".join(port_item_maps.steps(maps)) + "\n")
    return report, Selection(resources, queries, station_steps, {} if native else files)


def finish(directory, packages, dependencies, report, selection, *, native_pins=None, mixed_repeats=False):
    creative = port_catalog.entries(selection.files, dependencies)
    probes_to_build, checks = probes(directory, selection.resources, selection.queries, report, dependencies.values(),
                                     mixed_repeats=mixed_repeats)
    steps = list(selection.steps)
    # Saw filters can also select stonecutting recipes from sibling packages.
    # Wait for the pack-wide input witnesses before laying out the machines.
    depots = [c for c in report["cases"] if c.get("machine") in port_depot.TYPES]
    if depots:
        port_depot.saw_cycles(depots, report.get("recipes", ()))
        steps.append("\n".join(port_depot.depot_steps(depots)) + "\n")
    if report["unlocks"]:
        steps.insert(0, port_unlocks.steps(report["unlocks"]))
    gameplay = directory / "gameplay.txt"
    active = [*dependencies, *packages]
    tests = {gameplay: scenario(active, report["items"], report["blocks"], {}, steps, report.get("creatures"))}
    if creative:
        tests[directory / port_catalog.SCENARIO] = port_catalog.scenario(creative)
    if checks:
        tests[directory / "checks.txt"] = scenario([*active, *probes_to_build], {}, {}, checks, [])
    report["gameplay_sha256"] = hashlib.sha256(tests[gameplay]).hexdigest()
    port_jar.write_files(tests)
    return Trial([*packages, *probes_to_build], selection.resources, checks, creative, dict(native_pins or {}))


def generate(directory, pair, dependency_paths, excluded=None, *, installed=None, all_stations=False, catalog=False,
             native_pins=None, mixed_repeats=False):
    entry, release, _, _ = pair
    source = identity(entry, release)
    package = installed_name(entry) if installed else package_id(entry, source)
    paths = list(dependency_paths)
    if installed:
        paths.append(port_jar.safe_path(installed / (package + ".mmc")))
    dependencies = port_recipes.stage_dependencies(paths, directory, None if installed else package,
                                                  native_pins=native_pins)
    native = dependencies.pop(package) if installed else None
    report, selection = prepare(directory, pair, source, package, dependencies, excluded, native=native,
                                all_stations=all_stations, catalog=catalog)
    if not selection:
        return report, None
    port_jar.write_files(selection.files)
    trial = finish(directory, [package], dependencies, report, selection, native_pins=native_pins,
                   mixed_repeats=mixed_repeats)
    if native is None:
        report["tag_preflight"] = port_tags.preflight(report, {package: report}, dependencies.values())
    return report, trial
