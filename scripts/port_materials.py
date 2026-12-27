"""Measure placed blocks in a temporary world, independently of the generated Rust."""

import fnmatch
import math
import re
from pathlib import Path
from types import SimpleNamespace

import port_blocks
import port_jar
import port_native
import port_probe

PROBE = "port-material-probe"
TAGS = ("needs_stone_tool", "needs_iron_tool", "needs_diamond_tool",
        "mineable/axe", "mineable/hoe", "mineable/pickaxe", "mineable/shovel")


def collect(release, blocks):
    if not blocks:
        return []
    mining = {tag: port_blocks.mining_members(release, f"minecraft/tags/block/{tag}.json", blocks)
              for tag in TAGS}
    checks = []
    for key, spec in sorted(blocks.items()):
        expected = dict(hardness=spec["hardness"], resistance=spec["resistance"], emission=spec.get("emission", 0))
        if "map_color" in spec:
            expected["map_color"] = port_blocks.color_ids()[spec["map_color"]]
        elif "donor_map_color" in spec:
            expected["map_color"] = spec["donor_map_color"]
        # A tag supplied by another archive can still add members. Only assert
        # absence if the release's own included tag graph could be read in full.
        expected.update({tag: key in ids for tag, (ids, complete) in mining.items() if complete or key in ids})
        checks.append(dict(path=key, expected=expected))
    return checks


def reconcile(checks, source, dependencies):
    """Other active packages may add an ID directly or extend a tag used by a sibling."""
    # A literal strength argument is not evidence for any mining tag.
    by_id = {c["path"]: c["expected"] for c in checks if "factory_strength" not in c}
    for tag in TAGS:
        ids, complete = port_blocks.mining_members(source, f"minecraft/tags/block/{tag}.json",
                                                  by_id, dependencies)
        for key, expected in by_id.items():
            if key in ids:
                expected[tag] = True
            elif not complete and expected.get(tag) is False:
                del expected[tag]


def position(index):
    # Keep sources 16 blocks apart, out of reach of one another's emitted light.
    return 1032 + index % 16 * 16, 240 + index // 256 * 16, 1032 + index // 16 % 16 * 16


def build(directory, checks):
    if not 1 <= len(checks) <= 1024:
        raise ValueError("select between 1 and 1024 material checks")
    if len({c["path"] for c in checks}) != len(checks):
        raise ValueError("duplicate material check")
    rows = []
    for index, check in enumerate(checks):
        x, y, z = position(index)
        rows.append(f"{check['path']}\t{x}\t{y}\t{z}\n")
    header = "\t".join("minecraft:" + name for name in TAGS) + "\n"
    port_probe.build_probe(directory, PROBE, "materials", [header, *rows])
    return [[c] for c in checks]


def commands(groups):
    x, _, _ = position(min(15, len(groups) - 1))
    _, _, z = position(min(255, len(groups) - 1))
    steps = [f"cmd forceload add 1024 1024 {x} {z}"]
    for index, (check,) in enumerate(groups):
        key = check["path"]
        if not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", key):
            raise ValueError("invalid material block ID")
        x, y, z = position(index)
        if index < 256:
            steps.append(f"await-cmd 45 ^Test passed && execute if loaded {x} {y} {z}")
        # Factory-derived crop/thin-floor checks need dirt; ordinary probes keep
        # the existing stone support for default-state machine measurements.
        floor = "dirt" if "factory_strength" in check else "stone"
        steps.append(f"cmd setblock {x} {y-1} {z} minecraft:{floor}")
        steps.append(f"cmd setblock {x} {y} {z} {key}")
    replies = [f"^port_materials {i} " for i in range(len(groups))]
    # Allow lighting updates from the last placement to propagate.
    steps.extend(["wait 1", "cmd port_check_materials", "await-all 30 " + " && ".join(replies)])
    return steps


def apply_results(log, groups):
    replies = re.findall(r"(?m)^  ok: port_materials (\d+) (.+)$", log)
    if len(replies) != len(groups):
        raise ValueError("incomplete material probe response")
    for index, ((number, reply), (row,)) in enumerate(zip(replies, groups, strict=True)):
        if str(index) != number:
            raise ValueError("unexpected material probe response order")
        if reply == "missing":
            row["status"] = "missing block"
            continue
        hardness, resistance, light, bits, color = reply.split()
        observed = dict(hardness=float(hardness), resistance=float(resistance), emission=int(light), map_color=int(color))
        if (not all(math.isfinite(v) for v in observed.values()) or not 0 <= observed["emission"] <= 15
                or not 0 <= observed["map_color"] <= 255 or len(bits) != len(TAGS) or set(bits) - {"0", "1"}):
            raise ValueError("invalid material measurement")
        observed.update({tag: bit == "1" for tag, bit in zip(TAGS, bits, strict=True)})
        changes = [k for k, v in row["expected"].items() if not math.isclose(v, observed[k], rel_tol=1e-6)]
        row.update(observed=observed, differences=changes, status="differs" if changes else "matches")


def prepare(entries, directory, packages, patterns, sources, *, factory_strength=False):
    reports, checks, matched = [], [], set()
    kinds = ("blocks", "factory_strength") if factory_strength else ("blocks",)
    indexed = port_native.analyze_many([e["jar"] for e in entries], kinds)
    staged = port_probe.stage_releases(entries, directory, packages, PROBE, indexed)
    for source, (report, release, data) in zip(entries, staged, strict=True):
        blocks, skipped = data["blocks"]
        rules = Path(source["port"]) / "material-rules.json"
        if rules.is_file():
            from port_registrate import material_specs
            policy, _ = port_jar.decode(port_jar.safe_path(rules).read_bytes(), rules)
            extra = material_specs(source["jar"], policy, release.sha256)
            blocks = dict(blocks)
            for name, spec in extra.items():
                key = policy["namespace"] + ":" + name
                if key in blocks:
                    raise ValueError("duplicate native material owner: " + key)
                blocks[key] = spec
        factory_rows = {}
        if factory_strength:
            factory_rows, unresolved = data["factory_strength"]
            report["factory_strength_review"] = unresolved
            # A separately reviewed material policy is the ordinary authoritative
            # check; don't probe the same block twice via a literal factory lead.
            factory_rows = {key: row for key, row in factory_rows.items() if key not in blocks}
        available = blocks.keys() | factory_rows.keys() if factory_strength else blocks
        ids = set()
        for pattern in patterns or ["*"]:
            if found := fnmatch.filter(available, pattern):
                matched.add(pattern)
                ids.update(found)
        rows = collect(release, {key: blocks[key] for key in ids if key in blocks})
        if factory_strength:
            rows.extend(factory_rows[key] for key in sorted(ids & factory_rows.keys()))
        sources.append(SimpleNamespace(issues=release.issues,
                                       data={p: v for p, v in release.data.items() if "/tags/block/" in p}))
        reports.append(dict(report, checks=rows, review=skipped))
        checks.extend(rows)
    if missing := set(patterns) - matched:
        raise ValueError(f"no supported block matched {min(missing)!r}")
    return reports, build(directory, checks)


def verify(entries, args):
    sources = []

    def stage(entries, directory, packages, patterns):
        return prepare(entries, directory, packages, patterns, sources,
                       factory_strength=getattr(args, "factory_strength", False))

    def script(groups, support):
        sources.extend(port_jar.Release(path) for path in support)
        reconcile([c for c, in groups], SimpleNamespace(data={}, issues={}), sources)
        return commands(groups)

    return port_probe.run("materials", PROBE, entries, args, stage, apply_results, {"matches", "review"},
                          steps=script)
