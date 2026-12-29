#!/usr/bin/env python3
"""Rank port work and verify modules. See --audit, --capacity, --prepare-native --help, --prepare-stock --help, --run-cohort --help, --render-locked-json-settings --help and --render-locked-machine-results --help."""

import argparse
from concurrent.futures import ProcessPoolExecutor
import json
import subprocess
import sys
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

import port_audit
import port_capacity
import port_classfile
import port_data_maps
import port_ores
import port_patches
import port_structures
import port_worldgen
from port_jar import Release, decode, local_data, plan, reason


def family(path, value):
    _, kind, rest = path.split("/", 2)
    if kind in {"tags", "worldgen"}:
        return kind + "/" + rest.split("/", 1)[0]
    if isinstance(value, dict):
        if kind == "advancement" and rest.startswith("recipes/"):
            return "advancement/recipes"
        if kind in {"recipe", "loot_table"} and isinstance(value.get("type"), str):
            return kind + "/" + value["type"]
    return kind


def validate(entry):
    if (not isinstance(entry, dict) or not {"port", "jar"} <= entry.keys()
            or entry.keys() - {"port", "jar", "against"}
            or not all(isinstance(v, str) and v for v in entry.values())):
        raise ValueError("expected port, jar and optionally against as paths")


def inspect(entry, allowed, methods=None, *, allow_new=False):
    validate(entry)
    port = Path(entry["port"])
    if not allow_new and not (port / "Cargo.toml").is_file():
        raise ValueError(f"{port}: expected a Rust port with Cargo.toml")
    release = Release(entry["jar"])
    before = Release(entry["against"]) if "against" in entry else None
    changes = list(release.changes(before))
    data = [row["path"] for row in changes if row["kind"] == "data"]
    if before:
        # Compare previous and current releases against local edits exactly as --write would.
        rows = [row for row, _ in plan(release, before, port, data, allowed)]
    else:
        # A pack scan only reports absent paths. A hand port may have adapted the schema.
        local = local_data(port)
        maps = port_data_maps.reviewed(port)
        rows = []
        for name in data:
            if name in local and name not in release.issues:
                continue
            status = release.issues.get(name) or reason(name, release.data[name][0], allowed, maps) or "add"
            rows.append({"path": name, "status": status})
    ores, _ = port_ores.compare(release, before, port)
    patches = port_patches.audit(release, port, before)
    # Configured features ship in the engine's feature directory. Don't
    # report a missing legacy path when the corresponding native file matches.
    matched = {source for ore in ores for target, source in ore.get("paths", {}).items()
               if ore.get("status", {}).get(target) == "match"}
    if patches and patches["status"] == "matches":
        matched.update(source for row in patches["features"] for source in row["paths"].values())
    candidates = []
    for row in rows:
        if row["status"] in {"match", "absent"} or row["path"] in matched:
            continue
        name = row["path"]
        value = (release.data if name in release.data else before.data)[name][0]
        candidates.append(dict(row, family=family(name, value)))
    report = dict(entry, sha256=release.sha256, previous_sha256=before.sha256 if before else None,
                  entries=dict(Counter(row["kind"] for row in changes)), candidates=candidates, ores=ores,
                  structures=port_structures.inventory(release), patches=port_patches.inventory(release),
                  patch_check=patches, worldgen=port_worldgen.inventory(release))
    if methods and before:
        report["methods"] = methods.collect(entry["against"], entry["jar"], before, release, changes)
    return report


def _inspect_worker(args):
    entry, allowed, allow_new = args
    return inspect(entry, allowed, None, allow_new=allow_new)


def scan(entries, allowed, *, methods=False, allow_new=False, jobs=1):
    if not isinstance(entries, list) or not entries:
        raise ValueError("expected a nonempty JSON array of releases")
    reports, groups, seen = [], defaultdict(Counter), set()
    needs_method_batch = bool(methods and any(isinstance(entry, dict) and "against" in entry for entry in entries))
    workers = max(1, int(jobs or 1))
    with port_classfile.reuse_registration_process():
        if not needs_method_batch and workers > 1 and len(entries) > 1:
            tasks = [(entry, allowed, allow_new) for entry in entries]
            with ProcessPoolExecutor(max_workers=min(workers, len(entries))) as pool:
                raw_reports = list(pool.map(_inspect_worker, tasks))
            batch = None
        else:
            batch = port_classfile.MethodDiff() if methods else None
            raw_reports = [inspect(entry, allowed, batch, allow_new=allow_new) for entry in entries]
        for entry, report in zip(entries, raw_reports):
            key = (Path(report["port"]).resolve(), report["sha256"])
            if key in seen:
                raise ValueError(f"duplicate release for {entry['port']}: {entry['jar']}")
            seen.add(key)
            reports.append(report)
            for row in report["candidates"]:
                groups[row["family"], row["status"]][report["port"]] += 1
        if batch:
            batch.finish()
    families = [dict(family=kind, status=status, total=sum(ports.values()), ports=dict(ports))
                for (kind, status), ports in sorted(groups.items())]
    families.sort(key=lambda g: (-len(g["ports"]), -g["total"]))
    return {"families": families, "releases": reports}


def review_methods(report, limit):
    rows = report["methods"]
    print(report["port"], " ".join(f"{kind}={n}" for kind, n in sorted(report["entries"].items())))
    port_classfile.summarize(rows)
    changed = [(name, row) for name, row in rows.items() if row["status"] != "normalized"]
    for name, row in changed[:limit]:
        methods = [sign + method.partition("(")[0] for kind, sign in
                   (("added", "+"), ("removed", "-"), ("changed", "~")) for method in row.get(kind, ())]
        if row.get("metadata"):
            methods.append("metadata")
        if len(methods) > 6:
            methods = methods[:6] + [f"and {len(methods) - 6} more"]
        print(f"  {name.removesuffix('.class')}: {' '.join(methods) or row['status']}")
    if len(changed) > limit:
        print(f"  {len(changed) - limit} more. Use --json for all paths and signatures.")


def native_report(entries, *, preloaded=None):
    from port_native import release_pairs
    releases, groups, seen = [], defaultdict(Counter), set()
    for entry, release, declarations, updates in release_pairs(entries, ("items", "blocks", "crops"), preloaded=preloaded):
        key = (Path(entry["port"]).resolve(), release.sha256)
        if key in seen:
            raise ValueError(f"duplicate release for {entry['port']}: {entry['jar']}")
        seen.add(key)
        row = dict(entry, sha256=release.sha256)
        for kind, (supported, skipped) in declarations.items():
            row[kind] = dict(supported=sorted(supported), skipped=skipped, **updates.get(kind, {}))
            for reason in skipped.values():
                groups[kind, reason][entry["port"]] += 1
        releases.append(row)
    gaps = [dict(kind=kind, reason=reason, ports=dict(ports), total=sum(ports.values()))
            for (kind, reason), ports in groups.items()]
    gaps.sort(key=lambda row: (-len(row["ports"]), -row["total"], row["kind"], row["reason"]))
    return dict(releases=releases, gaps=gaps)


def plan_report(entries, allowed, *, args=None):
    """Use the same release, method, registration and policy checks for every planning entry point."""
    from concurrent.futures import ThreadPoolExecutor
    import port_plan
    from port_factory_receivers import reuse_class_tables
    from port_jar import reuse_release_metadata
    with reuse_release_metadata(), reuse_class_tables():
        paired = any(isinstance(entry, dict) and "against" in entry for entry in entries)
        # The planner's first pass uses the same host/queue ceiling as ordinary
        # scans. Method pairs stay serial; retain the existing eight-job cap.
        with port_capacity.batch_workers(args, 1 if paired else min(len(entries), 8), "scan") as scan_jobs:
            data = scan(entries, allowed, methods=True, allow_new=True, jobs=scan_jobs)
        if not isinstance(data, dict) or "releases" not in data:
            native = native_report(entries)
            return port_plan.build(data, native, entries)
        prescanned = port_plan.prescan(entries, data["releases"])
        with ThreadPoolExecutor(max_workers=1) as hooks_pool:
            hooks_future = hooks_pool.submit(port_plan.finish_hook_batches, prescanned)
            native = native_report(entries, preloaded=prescanned["native"])
            return port_plan.build(data, native, entries, prescanned=prescanned, hooks_future=hooks_future)


def review_native(report, limit):
    releases = report["releases"]
    print(f"Scanned {len(releases)} releases. Counts cover recognized declarations only.")
    for kind in ("items", "blocks", "crops"):
        supported = sum(len(row[kind]["supported"]) for row in releases)
        skipped = sum(len(row[kind]["skipped"]) for row in releases)
        print(f"{kind}: {supported} supported, {skipped} skipped")
    print("Items  Blocks  Crops  Release (+new, ~changed, -removed or unsupported)")
    for row in releases:
        summary = ""
        if "against" in row:
            for kind in ("items", "blocks", "crops"):
                delta = row[kind]
                summary += f"  {kind} +{len(delta['added'])} ~{len(delta['changed'])} -{len(delta['removed_or_unsupported'])}"
        print(f"{len(row['items']['supported']):5}  {len(row['blocks']['supported']):6}  "
              f"{len(row['crops']['supported']):5}  {Path(row['jar']).name}{summary}")
    print("Ports  Skips  Shared reasons for review")
    for gap in report["gaps"][:limit]:
        print(f"{len(gap['ports']):5}  {gap['total']:5}  {gap['kind']} / {gap['reason']}")


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path, help="JSON release list of {port, jar, [against]} (initial batch: {port, jar, sha256}) relative to the working directory")
    parser.add_argument("--recipe-type", action="append", default=[], help="allow a reviewed serializer")
    parser.add_argument("--json", action="store_true", help="include exact candidate paths and release digests")
    parser.add_argument("--limit", type=int, default=20, help="maximum number of summary rows")
    parser.add_argument("--methods", action="store_true", help="compare Java methods for entries with against (JDK 25+)")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--results", action="store_true", help="summarize a saved action results.json without a server")
    mode.add_argument("--plan", action="store_true", help="plan native work and check reviewed AI and spawn outputs")
    parser.add_argument("--goal-adapters", action="store_true",
                        help="show shared constructor drafts from --plan, filtered with --select")
    parser.add_argument("--port-dir", type=Path, help="Rust port for one JAR with --plan, --hooks, --modules, --initial-modules or a verification mode")
    parser.add_argument("--against", type=Path, help="previous release for a single JAR with --port-dir")
    mode.add_argument("--modules", action="store_true", help="check or refresh reviewed Rust modules in existing ports")
    mode.add_argument("--initial-modules", nargs="+", metavar="FAMILY",
                      help="generate missing reviewed outputs for one JAR or exact pinned manifest before separate --modules --adopt")
    parser.add_argument("--source-sha256", help="exact single initial release pin; a batch declares each sha256 in its manifest")
    parser.add_argument("--adopt", nargs="+", metavar="FAMILY", help="record matching policy-generated modules")
    parser.add_argument("--bind-factory", nargs="+", metavar="PATH",
                        help="add reviewed direct constructors to an existing locked factory module")
    parser.add_argument("--factory-group", nargs=3, metavar=("NAME", "METHOD", "LABELS"),
                        help="bind another registration method from the same reviewed owner")
    parser.add_argument("--regenerate", nargs="+", metavar="FAMILY",
                        help="refresh selected locked outputs after reviewing a generator change")
    extensions = parser.add_mutually_exclusive_group()
    extensions.add_argument("--extend-block-defaults", metavar="PRIOR_COMMIT",
                            help="add reviewed block-default rules only after exact prior tracked rule and lock proof")
    extensions.add_argument("--extend-constructor-widths", metavar="PRIOR_COMMIT",
                            help="add reviewed constructor widths after exact prior tracked layout and lock proof")
    extensions.add_argument("--extend-inventory-limits", metavar="PRIOR_COMMIT",
                            help="add reviewed physical stack limits after exact prior tracked layout and lock proof")
    extensions.add_argument("--extend-machine-owners", metavar="PRIOR_COMMIT",
                            help="append reviewed physical owner groups after exact prior tracked rule and lock proof")
    extensions.add_argument("--extend-settings", metavar="PRIOR_COMMIT",
                            help="append reviewed primary startup scalars or named JSON bindings after exact prior rules and lock proof")
    extensions.add_argument("--extend-block-strengths", metavar="PRIOR_COMMIT",
                            help="append literal block strength bindings after exact prior rules and lock proof")
    parser.add_argument("--write", action="store_true", help="apply reviewed module changes after preflight")
    mode.add_argument("--goals", action="store_true", help="survey native AI goals and release changes (JDK 25+)")
    mode.add_argument("--hooks", action="store_true", help="rank Java injection and event targets (JDK 25+)")
    parser.add_argument("--corpus-cache", type=Path, help="use a frozen corpus TSV and cached JARs with --hooks")
    mode.add_argument("--native", action="store_true",
                      help="rank shared item and block registration gaps, including release changes")
    mode.add_argument("--trial", action="store_true", help="build and exercise isolated generated ports")
    mode.add_argument("--verify-actions", type=Path, metavar="MODS", nargs="?", const=True,
                      help="run gameplay checks, building selected workspace mods unless given a package directory")
    mode.add_argument("--verify-client", type=Path, metavar="MODS", nargs="?", const=True,
                      help="run isolated client checks, building workspace mods unless given a package directory")
    parser.add_argument("--release-art", action="store_true",
                        help="let --verify-client use local release JAR art instead of packaged assets alone")
    parser.add_argument("--warm-client", action="store_true",
                        help="reuse a warm Minecraft client JVM across compatible --verify-client scenarios via client-batch")
    mode.add_argument("--verify-art", type=Path, metavar="MODS",
                      help="stage missing models on local package copies and check the served pack")
    parser.add_argument("--scenario", action="append", default=[],
                        help="select by name or * pattern, or by id:namespace:path or steps:name for server scenarios")
    parser.add_argument("--retry-from", type=Path, metavar="RESULTS",
                        help="run just failed, blocked or pending scenarios from a previous batch with fresh inputs")
    parser.add_argument("--list-scenarios", action="store_true",
                        help="list matching scenarios and missing packages without starting a server")
    generated = parser.add_mutually_exclusive_group()
    generated.add_argument("--pack-boot", action="store_true",
                           help="verify all selected native packages together through login, save and restart")
    assets = parser.add_mutually_exclusive_group()
    assets.add_argument("--packaged-assets-only", action="store_true",
                        help="disable release JAR and cache fallback during --pack-boot")
    assets.add_argument("--pinned-asset-sources-only", action="store_true",
                        help="refuse unpinned JAR candidates in ancestor caches before a release-asset boot")
    parser.add_argument("--require-resource-pack-fetch", action="store_true",
                        help="require the pack boot bot to fetch the exact served SHA-1 on both joins")
    parser.add_argument("--require-clean-served-pack", action="store_true",
                        help="verify a nonempty, placeholder-free served asset archive on both pack boots")
    generated.add_argument("--entities", action="store_true", help="check species and reviewed eggs with --verify-actions")
    generated.add_argument("--diets", action="store_true", help="exercise reviewed adult feeding with --verify-actions")
    generated.add_argument("--motion", action="store_true", help="exercise reviewed swimming with --verify-actions")
    generated.add_argument("--movement", action="store_true", help="exercise reviewed movement goals with --verify-actions")
    generated.add_argument("--breeding", action="store_true", help="check births and reload with --verify-actions")
    parser.add_argument("--no-cache", action="store_true", help="force fresh server runs with --verify-actions")
    mode.add_argument("--verify-items", type=Path, metavar="MODS",
                      help="compare item IDs and supported components with trusted .mmc packages")
    mode.add_argument("--verify-mobs", type=Path, metavar="MODS",
                      help="measure native mob dimensions and base attributes with trusted .mmc packages")
    mode.add_argument("--verify-targets", type=Path, metavar="MODS",
                      help="exercise direct attack-target priorities as a player changes game mode")
    mode.add_argument("--verify-blocks", dest="verify_materials", type=Path, metavar="MODS",
                      help="measure hardness, blast resistance, light and mining tags of placed blocks")
    mode.add_argument("--verify-worldgen", type=Path, metavar="MODS",
                      help="compare natural feature outputs before and after a server restart")
    parser.add_argument("--sample", nargs=4, action="append", metavar=("PLACED_ID", "X", "Y", "Z"),
                        help="check a placed feature in the 32-block cube starting at X Y Z")
    parser.add_argument("--dimension", help="dimension for --verify-worldgen (default minecraft:overworld)")
    parser.add_argument("--seed", dest="worldgen_seed", type=int, default=argparse.SUPPRESS,
                        help="reproduce a specific seed with --verify-worldgen")
    mode.add_argument("--verify-states", type=Path, metavar="MODS",
                      help="resolve release blockstate selectors against the native registry")
    mode.add_argument("--verify-tags", type=Path, metavar="MODS", help="check release tags against trusted .mmc packages")
    mode.add_argument("--verify-filters", type=Path, metavar="MODS",
                      help="check active recipe files against an explicit Java mod list")
    mode.add_argument("--verify-recipes", type=Path, metavar="MODS",
                      help="run release recipe inputs against trusted .mmc packages")
    parser.add_argument("--select", action="append", default=[], help="glob for a path, ID, goal helper or Java hook")
    parser.add_argument("--factory-strength", action="store_true",
                        help="also check literal strength overrides from block factories still under review")
    parser.add_argument("--loaded-mods", help="comma-separated Java mod IDs for recipe loader conditions")
    parser.add_argument("--ingredient-tags", type=Path, metavar="JAR",
                        help="also check direct alternatives and required members of this JAR's item tags")
    parser.add_argument("--with-package", action="append", default=[], metavar="NAME",
                        help="load an additional trusted native dependency without a reference jar")
    parser.add_argument("--with-pack", type=Path, metavar="FILE",
                        help="load a trusted JSON package list or workspace packs/<name>/pack.toml for every server case")
    parser.add_argument("--blocks", action="store_true", help="trial generated blocks with placement, loot and restart")
    parser.add_argument("--eat", action="store_true", help="also verify nutrition and saturation in Survival")
    parser.add_argument("--bin-dir", type=Path, help="directory containing pack-dev and moddedmc-bot")
    parser.add_argument("--client-jar", type=Path, help="check stock resources for --verify-art against a local client")
    parser.add_argument("--art-baseline", type=Path, help="retain verified displays from a prior art trial's results.json")
    parser.add_argument("--port-number", type=int, default=25565, help="trial server port")
    parser.add_argument("-j", "--jobs", type=port_capacity.jobs,
                        help="worker count or auto (default auto for scans, modules and initial batches, 1 for live checks)")
    args = parser.parse_args(argv)
    if args.limit < 1:
        parser.error("--limit must be positive")
    if args.factory_strength and not args.verify_materials:
        parser.error("--factory-strength requires --verify-blocks")
    if (args.blocks or args.eat) and not args.trial:
        parser.error("--blocks and --eat require --trial")
    verifying = (args.verify_actions or args.verify_client or args.verify_art or args.verify_items or args.verify_mobs or args.verify_materials
                 or args.verify_worldgen or args.verify_targets or args.verify_states or args.verify_tags or args.verify_recipes or args.verify_filters)
    automatic = args.pack_boot or args.entities or args.diets or args.motion or args.movement or args.breeding
    if (args.no_cache or automatic) and not args.verify_actions:
        parser.error("generated checks and --no-cache require --verify-actions")
    if args.packaged_assets_only and not args.pack_boot:
        parser.error("--packaged-assets-only requires --pack-boot")
    if args.pinned_asset_sources_only and not args.pack_boot:
        parser.error("--pinned-asset-sources-only requires --pack-boot")
    if args.require_resource_pack_fetch and not args.pack_boot:
        parser.error("--require-resource-pack-fetch requires --pack-boot")
    if args.require_clean_served_pack and not args.require_resource_pack_fetch:
        parser.error("--require-clean-served-pack requires --require-resource-pack-fetch")
    if args.scenario and not (args.verify_actions or args.verify_client):
        parser.error("--scenario requires --verify-actions or --verify-client")
    if args.retry_from and not args.scenario:
        parser.error("--retry-from filters the current --scenario selection")
    if args.verify_client and not args.scenario:
        parser.error("--verify-client requires --scenario")
    if args.release_art and not args.verify_client:
        parser.error("--release-art requires --verify-client")
    if args.warm_client and not args.verify_client:
        parser.error("--warm-client requires --verify-client")
    if automatic and args.scenario:
        parser.error("choose generated checks or explicit scenarios")
    if args.list_scenarios and not (args.scenario or args.pack_boot or (args.verify_actions and not automatic)):
        parser.error("--list-scenarios requires --scenario, --pack-boot or a handler selection with --verify-actions")
    if (args.scenario or args.pack_boot) and (args.select or args.against):
        parser.error("use current releases without handler selection for explicit scenarios or --pack-boot")
    if args.goal_adapters and not args.plan:
        parser.error("--goal-adapters requires --plan")
    if args.select and not (verifying or args.hooks or args.goal_adapters):
        parser.error("--select requires --hooks, --goal-adapters or a verification mode")
    if args.verify_worldgen:
        if not args.sample or args.select:
            parser.error("--verify-worldgen needs --sample PLACED_ID X Y Z instead of --select")
    elif args.sample or args.dimension is not None or hasattr(args, "worldgen_seed"):
        parser.error("--sample, --dimension and --seed require --verify-worldgen")
    if args.with_package and not verifying:
        parser.error("--with-package requires a verification mode")
    if args.with_pack:
        if not args.verify_actions:
            parser.error("--with-pack requires --verify-actions")
        import port_checks
        try:
            args.with_package = sorted(set(args.with_package) | port_checks.support_pack(args.with_pack))
        except (OSError, ValueError) as error:
            parser.error(str(error))
    if args.ingredient_tags and not args.verify_recipes:
        parser.error("--ingredient-tags requires --verify-recipes")
    if args.loaded_mods is not None and not (args.verify_recipes or args.verify_filters):
        parser.error("--loaded-mods requires --verify-recipes or --verify-filters")
    if args.verify_filters and not args.loaded_mods:
        parser.error("--verify-filters requires --loaded-mods")
    if args.bin_dir and not (args.trial or verifying):
        parser.error("--bin-dir requires a trial or verification mode")
    if args.client_jar and not args.verify_art:
        parser.error("--client-jar requires --verify-art")
    if args.art_baseline and not args.verify_art:
        parser.error("--art-baseline requires --verify-art")
    if args.blocks and args.eat:
        parser.error("--eat requires an item trial")
    single = args.plan or args.hooks or args.modules or args.initial_modules or verifying
    jar = args.manifest.suffix.lower() == ".jar"
    if args.port_dir and not (single and jar):
        parser.error("--port-dir requires a single JAR and --plan, --hooks, --modules, --initial-modules or a verification mode")
    if jar and not single:
        parser.error("this mode requires a release manifest")
    if jar and not args.port_dir:
        parser.error("provide the existing or prospective --port-dir for this JAR")
    if args.factory_group and not args.bind_factory:
        parser.error("--factory-group requires --bind-factory")
    if (args.adopt or args.regenerate or args.bind_factory) and not args.modules:
        parser.error("--adopt, --regenerate and --bind-factory require --modules")
    for prior, option in ((args.extend_block_defaults, "--extend-block-defaults"),
                          (args.extend_constructor_widths, "--extend-constructor-widths"),
                          (args.extend_inventory_limits, "--extend-inventory-limits"),
                          (args.extend_machine_owners, "--extend-machine-owners"),
                          (args.extend_settings, "--extend-settings"),
                          (args.extend_block_strengths, "--extend-block-strengths")):
        if prior is not None and (not args.modules or args.against or args.adopt or args.regenerate or args.bind_factory
                                  or args.factory_group or len(prior) != 40
                                  or any(ch not in "0123456789abcdef" for ch in prior)):
            parser.error(f"{option} requires --modules and a full prior commit, separately from adoption, regeneration or updates")
    if args.write and not (args.modules or args.initial_modules):
        parser.error("--write requires --modules or --initial-modules")
    if args.source_sha256 and not args.initial_modules:
        parser.error("--source-sha256 requires --initial-modules")
    if args.initial_modules and (args.against or (not args.port_dir and args.source_sha256)):
        parser.error("--initial-modules needs a reviewed JAR with --port-dir or a pinned manifest; no --against or batch --source-sha256")
    if args.against and not args.port_dir:
        parser.error("--against requires a single JAR with --port-dir")
    if args.adopt and (not args.port_dir or args.against):
        parser.error("--adopt requires one reviewed release with --port-dir")
    if args.corpus_cache and args.port_dir:
        parser.error("use either a corpus or a single JAR")
    if args.corpus_cache and not args.hooks:
        parser.error("--corpus-cache requires --hooks")
    if (args.trial or verifying or args.native or args.hooks or args.goals or args.modules or args.initial_modules) and (args.recipe_type or args.methods):
        parser.error("--recipe-type and --methods are for release scans")
    return parser, args, verifying


def locked_binding_main(argv, family):
    modes = {
        "settings": ("render-locked-json-settings", "settings"),
        "maps": ("render-locked-native-item-fuel-defaults", "native item fuel defaults"),
        "machine": ("render-locked-machine-results", "machine results"),
        "machine_envelopes": ("render-locked-native-machine-envelopes", "native machine envelopes"),
        "models": ("render-locked-native-pose-rows", "native pose rows"),
        "layouts": ("render-locked-saved-banks", "fixed saved banks"),
        "native_screen_slots": ("render-locked-native-screen-slots", "native screen slots"),
        "block_defaults": ("render-locked-boolean-variants", "native boolean variants"),
        "block_domain_fragments": ("render-locked-domain-fragments", "native domain property fragments"),
        "item_stack_limits": ("render-locked-native-stack-limits", "native stack limits"),
        "machine_owners": ("render-locked-native-machine-owner-unions", "native machine owner unions"),
        "tool": ("render-locked-native-armor-components", "native armor components"),
        "scalar_components": ("render-locked-native-scalar-stack-bindings", "native scalar stack bindings"),
    }
    if family not in modes:
        raise ValueError("unsupported retained native binding family")
    mode, label = modes[family]
    parser = argparse.ArgumentParser(
        prog=f"port_batch.py --{mode}",
        description=("Adopt exact protected prior compiled standalone armor artifacts without extracting a release."
                     if family == "tool" else
                     f"Render native bindings of a trusted protected prior {label} lock, without extracting a release."))
    parser.add_argument("manifest", type=Path, help="JSON array of exact {port} entries; no archive paths")
    parser.add_argument("--prior-commit", required=True, help="full verified protected prior Git commit")
    parser.add_argument("--write", action="store_true", help="publish the pure binding output and updated lock")
    parser.add_argument("--json", action="store_true", help="include retained evidence and exact output digests")
    parser.add_argument("--receipt-patch", action="store_true",
                        help="include bounded reversible generated file byte patches in the JSON receipt")
    args = parser.parse_args(argv)
    if args.receipt_patch and not args.json:
        parser.error("--receipt-patch requires --json")
    try:
        import port_modules
        from port_jar import safe_path

        with safe_path(args.manifest.absolute()).open("rb") as file:
            raw = file.read((1 << 20) + 1)
        if len(raw) > 1 << 20:
            raise ValueError(f"locked {label} render manifest exceeds the input bound")
        entries = decode(raw, args.manifest)[0]
        render = {
            "settings": port_modules.render_locked_json_settings,
            "maps": port_modules.render_locked_native_item_fuel_defaults,
            "machine": port_modules.render_locked_machine_results,
            "machine_envelopes": port_modules.render_locked_native_machine_envelopes,
            "models": port_modules.render_locked_native_pose_rows,
            "layouts": port_modules.render_locked_saved_banks,
            "native_screen_slots": port_modules.render_locked_native_screen_slots,
            "block_defaults": port_modules.render_locked_boolean_variants,
            "block_domain_fragments": port_modules.render_locked_domain_fragments,
            "item_stack_limits": port_modules.render_locked_native_stack_limits,
            "machine_owners": port_modules.render_locked_native_machine_owner_unions,
            "tool": port_modules.render_locked_native_armor_components,
            "scalar_components": port_modules.render_locked_native_scalar_stack_bindings,
        }[family]
        if args.receipt_patch:
            rows = port_modules.render_locked_binding(entries, args.prior_commit, family,
                                                      write=args.write, receipt_patch=True)
        else:
            rows = render(entries, args.prior_commit, write=args.write)
        if args.json:
            print(json.dumps({"fresh_archive_verified": False, "ports": rows}, sort_keys=True, indent=2))
        else:
            for row in rows:
                detail = ", ".join(row["changes"]) or "unchanged"
                print(f"{row['port']}: {detail} (retained {label} binding render; no fresh archive proof)")
        return port_audit.module_exit(rows, args.write)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))


def locked_json_settings_main(argv):
    return locked_binding_main(argv, "settings")


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == ["--audit"]:
        return port_audit.main(argv[1:])
    if argv == ["--capacity"]:
        port_capacity.describe()
        return 0
    if argv[:1] == ["--prune"]:
        import port_prune
        return port_prune.main(argv[1:])
    if argv[:1] == ["--prepare-native"]:
        from importer_cohort import prepare_native
        return prepare_native(argv[1:])
    if argv[:1] == ["--prepare-stock"]:
        from importer_cohort import prepare_stock
        return prepare_stock(argv[1:])
    if argv[:1] == ["--run-cohort"]:
        from importer_cohort import main as cohort
        return cohort(argv[1:])
    if argv[:1] == ["--render-locked-json-settings"]:
        return locked_json_settings_main(argv[1:])
    if argv[:1] == ["--render-locked-native-item-fuel-defaults"]:
        return locked_binding_main(argv[1:], "maps")
    if argv[:1] == ["--render-locked-machine-results"]:
        return locked_binding_main(argv[1:], "machine")
    if argv[:1] == ["--render-locked-native-machine-envelopes"]:
        return locked_binding_main(argv[1:], "machine_envelopes")
    if argv[:1] == ["--render-locked-native-pose-rows"]:
        return locked_binding_main(argv[1:], "models")
    if argv[:1] == ["--render-locked-saved-banks"]:
        return locked_binding_main(argv[1:], "layouts")
    if argv[:1] == ["--render-locked-native-screen-slots"]:
        return locked_binding_main(argv[1:], "native_screen_slots")
    if argv[:1] == ["--render-locked-boolean-variants"]:
        return locked_binding_main(argv[1:], "block_defaults")
    if argv[:1] == ["--render-locked-domain-fragments"]:
        return locked_binding_main(argv[1:], "block_domain_fragments")
    if argv[:1] == ["--render-locked-native-stack-limits"]:
        return locked_binding_main(argv[1:], "item_stack_limits")
    if argv[:1] == ["--render-locked-native-machine-owner-unions"]:
        return locked_binding_main(argv[1:], "machine_owners")
    if argv[:1] == ["--render-locked-native-armor-components"]:
        return locked_binding_main(argv[1:], "tool")
    if argv[:1] == ["--render-locked-native-scalar-stack-bindings"]:
        return locked_binding_main(argv[1:], "scalar_components")
    parser, args, verifying = parse_args(argv)
    try:
        if args.results:
            import port_checks
            return port_checks.inspect(args.manifest, args.limit, args.json)
        if args.port_dir:
            entries = [dict(port=str(args.port_dir), jar=str(args.manifest))]
            if args.against:
                entries[0]["against"] = str(args.against)
        if args.initial_modules:
            import port_modules
            if args.port_dir:
                rows = [port_modules.initial_modules(args.port_dir, args.manifest, args.initial_modules,
                                                     expected=args.source_sha256, write=args.write)]
            else:
                entries, _ = decode(args.manifest.read_bytes(), args.manifest)
                if not isinstance(entries, list) or not entries:
                    raise ValueError("expected a nonempty array of pinned initial releases")
                with port_capacity.batch_workers(args, len(entries), "modules") as jobs:
                    rows = port_modules.initial_batch(entries, args.initial_modules,
                                                      write=args.write, jobs=jobs)
            if args.json:
                print(json.dumps(rows[0] if args.port_dir else rows, sort_keys=True, indent=2))
            else:
                state = "created" if args.write else "missing"
                for row in rows:
                    detail = state + " " + ", ".join(row["changes"]) if row["changes"] else "matches"
                    print(f"{row['port']} ({', '.join(row['modules'])}) {detail}; receipt unchanged")
            return port_audit.module_exit(rows, args.write)
        if args.plan or args.modules or args.verify_actions or args.verify_client or args.verify_art:
            if not args.port_dir:
                entries, _ = decode(args.manifest.read_bytes(), args.manifest)
            if args.modules or args.verify_actions or args.verify_client or args.verify_art:
                if not isinstance(entries, list) or not entries:
                    raise ValueError("expected a nonempty JSON array of releases")
                for entry in entries:
                    validate(entry)
            if args.verify_art:
                import port_art_trial
                return port_art_trial.verify(entries, args)
            if args.verify_actions:
                import port_checks
                if args.verify_actions is True:
                    args.verify_actions = None
                return port_checks.verify(entries, args)
            if args.verify_client:
                import port_clients
                if args.verify_client is True:
                    args.verify_client = None
                return port_clients.verify(entries, args)
            if args.modules:
                import port_modules
                extension = {name: value for name, value in (
                    ("extend_block_defaults", args.extend_block_defaults),
                    ("extend_constructor_widths", args.extend_constructor_widths),
                    ("extend_inventory_limits", args.extend_inventory_limits),
                    ("extend_machine_owners", args.extend_machine_owners),
                    ("extend_settings", args.extend_settings),
                    ("extend_block_strengths", args.extend_block_strengths),
                ) if value is not None}
                with port_capacity.batch_workers(args, len(entries), "modules") as jobs:
                    rows = port_modules.refresh(entries, args.adopt or (), regenerate=args.regenerate or (),
                                                bind_factory=args.bind_factory or (), factory_group=args.factory_group or (),
                                                write=args.write, explicit=bool(args.port_dir), jobs=jobs, **extension)
                if args.json:
                    print(json.dumps(rows, sort_keys=True, indent=2))
                else:
                    for row in rows:
                        state = "updated" if args.write else "pending"
                        detail = state + " " + ", ".join(row["changes"]) if row["changes"] else "unchanged"
                        print(f"{row['port']} ({', '.join(row['modules'])}) {detail}")
                return port_audit.module_exit(rows, args.write)
            import port_plan
            report = plan_report(entries, set(args.recipe_type), args=args)
            if args.goal_adapters:
                report = port_plan.shared_goals(report, args.select)
            if args.json:
                print(json.dumps(report, sort_keys=True, indent=2))
            elif args.goal_adapters:
                port_plan.shared_goal_summary(report, args.limit)
            else:
                port_plan.summary(report, args.limit)
            port_audit.measure("plan", dict(planned=len(entries), drift=len(report["drift"])))
            return int(bool(report["drift"]))
        if args.corpus_cache:
            import port_hooks
            entries, missing = port_hooks.corpus_entries(args.manifest, args.corpus_cache)
        elif not args.port_dir:
            entries, _ = decode(args.manifest.read_bytes(), args.manifest)
        if args.trial or verifying or args.native or args.hooks or args.goals:
            if not isinstance(entries, list) or not entries:
                raise ValueError("expected a nonempty JSON array of releases")
            for entry in entries:
                validate(entry)
            if args.goals:
                import port_goals
                from port_factory_receivers import reuse_class_tables
                from port_jar import reuse_release_metadata
                with reuse_release_metadata(), reuse_class_tables():
                    report = port_goals.batch(entries)
                if args.json:
                    print(json.dumps(report, sort_keys=True, indent=2))
                else:
                    port_goals.summary(report, args.limit)
                return 0
            if args.hooks:
                import port_hooks
                report = port_hooks.report(entries, args.select)
                if args.corpus_cache:
                    report["uncached"] = missing
                if args.json:
                    print(json.dumps(report, indent=2, sort_keys=True))
                else:
                    port_hooks.summary(report, args.limit)
                return 0
            if args.native:
                from port_factory_receivers import reuse_class_tables
                from port_jar import reuse_release_metadata
                with reuse_release_metadata(), reuse_class_tables():
                    report = native_report(entries)
                if args.json:
                    print(json.dumps(report, sort_keys=True, indent=2))
                else:
                    review_native(report, args.limit)
                return 0
            if args.verify_items:
                from port_item_probe import verify
                return verify(entries, args)
            if args.verify_mobs:
                from port_mob_probe import verify
                return verify(entries, args)
            if args.verify_targets:
                from port_targets import verify
                return verify(entries, args)
            if args.verify_materials:
                from port_materials import verify
                return verify(entries, args)
            if args.verify_worldgen:
                return port_worldgen.verify(entries, args)
            if args.verify_states:
                from port_states import verify
                return verify(entries, args)
            if args.verify_tags:
                from port_tags import verify
                return verify(entries, args)
            if args.verify_filters:
                from port_filter_probe import verify
                return verify(entries, args)
            if args.verify_recipes:
                from port_recipe_probe import verify
                return verify(entries, args)
            from port_trial import trial
            return trial(entries, args)
        if not isinstance(entries, list) or not entries:
            raise ValueError("expected a nonempty JSON array of releases")
        paired = args.methods and any(isinstance(e, dict) and "against" in e for e in entries)
        with port_capacity.batch_workers(args, 1 if paired else len(entries), "scan") as jobs:
            report = scan(entries, set(args.recipe_type), methods=args.methods, jobs=jobs)
    except (OSError, ValueError, zipfile.BadZipFile, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(report, sort_keys=True, indent=2))
    else:
        print(f"Scanned {len(entries)} releases. Check the listed differences against gameplay.")
        for release in report["releases"]:
            if "methods" in release:
                review_methods(release, args.limit)
        print("Ports  Files  Family, status and examples")
        for row in report["families"][:args.limit]:
            ports = Counter(row["ports"])
            examples = ", ".join(f"{Path(p).name} ({n})" for p, n in ports.most_common(3))
            print(f"{len(ports):5}  {row['total']:5}  {row['family']} [{row['status']}]  {examples}")
    return 0


if __name__ == "__main__":
    sys.exit(port_audit.run(main, "batch"))
