#!/usr/bin/env python3
"""Check append-only Legendary command/egg/native registry connections.

The host build gate is shared with other workers. This cheap source-level
check catches wrong tree indices, missing native egg kinds and unregistered
AI goal keys before taking the exclusive Cargo/runtime gate. It never
claims to establish live gameplay or graphical-client compatibility.
"""

from __future__ import annotations

from pathlib import Path
import re

MOD = Path(__file__).resolve().parents[1]
SOURCE = MOD / "src"
SCENARIOS = MOD.parents[1] / "tests" / "scenarios"

SPECIES: dict[str, tuple[str, str, int]] = {
    "eye": ("wandering_eye", "WANDERING_EYE", 38),
    "fungus": ("warped_fungussus", "WARPED_FUNGUSSUS", 47),
    "fractured": ("fractured", "FRACTURED", 56),
    "flameborn": ("flameborn_warrior", "FLAMEBORN_WARRIOR", 65),
    "apostle": ("fractured_apostle", "FRACTURED_APOSTLE", 74),
    "dune": ("dune_sentinel", "DUNE_SENTINEL", 83),
    "guard": ("haunted_guard", "HAUNTED_GUARD", 92),
    "knight": ("haunted_knight", "HAUNTED_KNIGHT", 101),
    "flameborn-guard": ("flameborn_guard", "FLAMEBORN_GUARD", 110),
}


def required(text: str, fragment: str, detail: str) -> None:
    assert fragment in text, f"{detail}: missing {fragment!r}"


def command_tree() -> int:
    source = (SOURCE / "encounters.rs").read_text(encoding="utf-8")
    # Each Node has parent/name as its first two fields. Nested argument
    # braces do not interfere with these append-only command declarations.
    nodes = re.findall(
        r'\bNode\s*\{\s*parent:\s*(None|Some\(\d+\)),\s*name:\s*"([^"]+)"',
        source,
    )
    assert len(nodes) >= 119, f"only {len(nodes)} nodes; expected appended Flameborn Guard"
    for index, (parent, _name) in enumerate(nodes):
        if parent == "None":
            continue
        parent_index = int(parent[5:-1])
        assert parent_index < index, (
            f"node {index}: parent {parent_index} cannot point forward "
            "or at itself"
        )

    for label, (module, prefix, root) in SPECIES.items():
        assert nodes[root] == ("None", label), f"root {label!r} moved from {root}"
        assert nodes[root + 1] == (f"Some({root})", "spawn")
        assert nodes[root + 5] == (f"Some({root})", "find")
        for offset in (2, 3, 4, 6, 7, 8):
            expected_parent = root + offset - 1
            assert nodes[root + offset] == (
                f"Some({expected_parent})",
                ("x", "y", "z")[(offset - 2) % 4 if offset <= 4 else offset - 6],
            ), f"{label}: broken coordinate node {root + offset}"
        required(
            source,
            f"tag: Some({prefix}_SPAWN_COMMAND)",
            f"{module} spawn terminal",
        )
        required(
            source,
            f"tag: Some({prefix}_FIND_COMMAND)",
            f"{module} find terminal",
        )
        required(source, f"{module}::register(registry)?;", module)
        required(source, f"{module}::owns_goal(key)", module)
        hurt_args = (
            "world, mob"
            if module == "haunted_knight"
            else "world, mob, damage, amount"
            if module == "flameborn_guard"
            else "damage"
        )
        required(source, f"{module}::damage_allowed({hurt_args})", module)
        required(source, f"Some({module}::ID)", module)
        required(source, f"({module}::ID, ", f"{module} spawn/find dispatch")
        required(source, f"ai.on_hurt(registry, {module}::ID, hurt)?;", module)
        assert (SOURCE / f"{module}.rs").is_file(), f"missing {module}.rs"
        assert (
            MOD / "resources/data/legendary_monsters/loot_table/entities"
            / f"{module}.json"
        ).is_file(), f"missing native loot for {module}"
    return len(nodes)


def eggs() -> int:
    source = (SOURCE / "eggs.rs").read_text(encoding="utf-8")
    ids = re.findall(r'\bEgg\s*\{\s*id:\s*"([^"]+)"', source)
    assert len(ids) == 13, f"expected thirteen registered native eggs, found {ids}"
    assert len(set(ids)) == len(ids), "duplicate egg identity"
    assert all(id.endswith("_spawn_egg") for id in ids)
    for module, *_ in SPECIES.values():
        required(source, f'id: "{module}_spawn_egg"', module)
        required(source, f"crate::{module}::ID", module)
    return len(ids)


def goal_keys() -> int:
    found: dict[int, str] = {}
    modules = [module for module, *_ in SPECIES.values()] + ["wilds"]
    for module in modules:
        source = (SOURCE / f"{module}.rs").read_text(encoding="utf-8")
        if module == "wilds":
            required(source, "pub fn goal(", f"{module} goal dispatcher")
        else:
            required(source, "pub fn owns_goal(", f"{module} goal dispatcher")
            required(source, "pub fn damage_allowed(", f"{module} hurt callback")
        required(source, "pub fn register(", f"{module} registry")
        keys = re.findall(
            r"const\s+[A-Z_]+:\s*u64\s*=\s*(0x[0-9a-fA-F_]+)\s*;",
            source,
        )
        assert len(keys) >= (8 if module == "wilds" else 4), f"{module}: no native goal keys"
        for key in keys:
            value = int(key.replace("_", ""), 16)
            assert value not in found, (
                f"{module} key {key} collides with {found.get(value)}"
            )
            found[value] = module
    return len(found)


def scenario_fixtures() -> int:
    cases = {
        "legendary-monsters-bomber-multiplayer.txt": (
            "bomber-goat-retaliation-ignored",
            "bomber-second-target-damaged",
        ),
        "legendary-monsters-chorusling-float.txt": (
            "minecraft:water",
            "Motion",
        ),
        "legendary-monsters-chorusling-retaliation-restart.txt": (
            "76, 77, 87, 67, 2,",
            "chorusling-retaliation-resumed-after-restart",
            "chorusling-bystander-still-full",
        ),
        "legendary-monsters-wild-multiplayer.txt": (
            "76, 77, 87, 67, 2,",
            "stop\nstart",
        ),
        "legendary-monsters-haunted-knight.txt": (
            "76, 77, 72, 75, 2,",
            "knight-source-blade-loot",
        ),
        "legendary-monsters-haunted-knight-multiplayer.txt": (
            "76, 77, 72, 75, 2,",
            "stop\nstart",
        ),
        "legendary-monsters-flameborn-guard.txt": (
            "legendary flameborn-guard spawn",
            "tag=flameborn_guard_probe,x=1044.5,y=101,z=1021.5,distance=..3,limit=1] Pos",
            "legendary_monsters:enderitium_gem",
        ),
        "legendary-monsters-flameborn-guard-egg.txt": (
            "legendary_monsters:flameborn_guard_spawn_egg",
            "minecraft:wither_skeleton_spawn_egg",
            "Flameborn Guard found 1: id=",
        ),
    }
    for name, fragments in cases.items():
        path = SCENARIOS / name
        assert path.is_file(), f"missing dedicated scenario {path}"
        source = path.read_text(encoding="utf-8")
        for fragment in fragments:
            required(source, fragment, name)
    return len(cases)


def source_ai_contracts() -> int:
    wilds = (SOURCE / "wilds.rs").read_text(encoding="utf-8")
    guard = (SOURCE / "haunted_guard.rs").read_text(encoding="utf-8")
    knight = (SOURCE / "haunted_knight.rs").read_text(encoding="utf-8")
    flameborn_guard = (SOURCE / "flameborn_guard.rs").read_text(encoding="utf-8")
    contracts = [
        (wilds, "pub const BOMBER_FLOAT", "Bomber FloatGoal"),
        (wilds, "pub const CHORUS_FLOAT", "Chorusling FloatGoal"),
        (wilds, "fn float_jump_due", "80% water jump chance"),
        (wilds, "fn repath_delay", "source 4–10 tick path refresh"),
        (wilds, "source_retaliation_allowed(type_id, chorusling)", "Bomber Goat rejection"),
        (wilds, "mobs.by_uuid(world, &uuid)", "persistent attacker identity"),
        (wilds, "crate::wandering_eye::ID", "AbstractFlameborn target set"),
        (guard, "fn source_priority(", "Haunted target-selector priorities"),
        (guard, "fn challenger_preempts(", "equal-priority target stickiness"),
        (guard, "area_attack_target(entity)", "source living/team sweep filter"),
        (guard, "fn straight_attack_bounds(", "StraightLineAreaAttack AABB"),
        (knight, "haunted_guard::select_target(world, mob)", "shared Haunted target selector"),
        (knight, "fn in_sweep(", "Haunted Knight source area sweep"),
        (flameborn_guard, "const SINGLE_DURATION: u8 = 40;", "Flameborn Guard single sweep duration"),
        (flameborn_guard, "const DOUBLE_DURATION: u8 = 60;", "Flameborn Guard double sweep duration"),
        (flameborn_guard, "const BLOCK_COOLDOWN: u8 = 60;", "Flameborn Guard block cooldown"),
        (flameborn_guard, "fn teleport_behind_target(", "Flameborn Guard block teleport"),
        (flameborn_guard, "fn safe_landing(", "Flameborn Guard collision-safe teleport"),
    ]
    for source, fragment, label in contracts:
        required(source, fragment, label)
    return len(contracts)


if __name__ == "__main__":
    node_count = command_tree()
    egg_count = eggs()
    goal_count = goal_keys()
    scenario_count = scenario_fixtures()
    contract_count = source_ai_contracts()
    print(
        f"Native registry check: {node_count} command nodes, "
        f"{egg_count} spawn eggs, {goal_count} distinct AI goal keys, "
        f"{scenario_count} dedicated regression fixtures, "
        f"{contract_count} source-AI contracts: PASS"
    )
