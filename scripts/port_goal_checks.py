"""Generate live movement checks for reviewed logical species."""

import json
import re

from port_goal_bindings import check_template
from port_motion_checks import spawn_routes
from port_spawns import resource


def actions(sdk):
    """One movement obligation per goal or lure item."""
    if sdk.get("tempt"):
        return [f"lure/{item}" for item in sdk["tempt"]]
    if "check" in sdk:
        return [sdk["check"]]
    if sdk.get("native") == "TryFindWater":
        return ["find-water"]
    if sdk.get("navigation") in {"BABY_ESCAPE_DANGER", "FOLLOW_PARENT"}:
        return [sdk["navigation"].lower()]
    return []


def cases(policy, chosen, *, client=False, eggs=None):
    """Keep just the reviewed goals that have an observable movement check."""
    result = {}
    items = spawn_routes(eggs, chosen)
    for kind, rows in chosen.items():
        goals = []
        for row in rows:
            sdk = row["sdk"]
            if sdk.get("tempt") or not client and actions(sdk):
                goals.append({"sdk": sdk})
        if goals:
            result[kind] = dict(carrier=policy[kind].get("carrier"), goals=goals)
            if kind in items and any("check" in row["sdk"] for row in goals):
                result[kind]["egg"] = items[kind]
    return result


def adapter_checks(policy, chosen):
    """Only reviewed local templates may choose commands. Releases supply IDs and goal keys."""
    groups = {}
    for kind, rows in sorted(chosen.items()):
        for row in rows:
            sdk = row["sdk"]
            if "check" in sdk:
                groups.setdefault(sdk["check"], []).append((kind, sdk))
    for name, members in groups.items():
        path = check_template(name)
        text = path.read_text(encoding="utf8")
        before, _, rest = text.partition("# @each\n")
        body, end, after = rest.partition("# @end\n")
        if (not end or text.count("# @each\n") != 1 or text.count("# @end\n") != 1
                or "{{" in before or "{{" in after or "{{kind}}" not in body or "{{goal}}" not in body
                or re.search(r"\{\{(?!(?:kind|pattern|goal|egg)\}\})", body)):
            raise ValueError(f"{path}: invalid goal check template")
        yield from before.splitlines()
        for kind, sdk in members:
            egg = policy[kind].get("egg")
            summon = "egg" in policy[kind] and egg is None and "# @summon " in body
            if not resource(kind) or "{{egg}}" in body and not (resource(egg) or summon):
                raise ValueError(f"{kind}: {name} needs a unique release spawn egg")
            key = str(int(sdk["sha256"][:16], 16))
            yield f"# @case {kind} {name} check"
            for line in body.splitlines():
                if line.startswith("# @egg ") and summon or line.startswith("# @summon ") and not summon:
                    continue
                line = line.removeprefix("# @egg ").removeprefix("# @summon ")
                if "{{egg}}" in line and not egg:
                    raise ValueError(f"{path}: egg command on a summon route")
                yield (line.replace("{{kind}}", kind).replace("{{pattern}}", re.escape(kind))
                       .replace("{{goal}}", key).replace("{{egg}}", egg or ""))
        yield "# @shared cleanup"
        yield from after.splitlines()


def water_checks(kinds):
    # Grounded fish can flop before their next AI turn. Inspect the first
    # requested target while frozen, before the command can be overwritten.
    yield "cmd gamemode creative keeper"
    for start in range(0, len(kinds), 16):
        base = 1024 + start * 4
        pens = [(kind, base + 7 + i % 4 * 16, 1031 + i // 4 * 16)
                for i, kind in enumerate(kinds[start:start+16])]
        yield "# @shared setup"
        yield f"cmd tp keeper {base+32}.5 151 1056.5"
        # The fills cover 16 chunks even when there are only a few fish.
        loaded = " ".join(f"if loaded {base+dx} 149 {1024+dz}" for dx in range(0, 64, 16) for dz in range(0, 64, 16))
        yield f"await-cmd 45 ^Test passed && execute {loaded}"
        yield f"cmd fill {base} 148 1024 {base+63} 149 1087 minecraft:stone"
        yield f"cmd fill {base} 150 1024 {base+63} 156 1087 minecraft:air"
        yield "cmd tick freeze"
        yield "await 10 The game is frozen"
        for kind, x, z in pens:
            yield f"# @case {kind} find-water setup"
            yield f"cmd setblock {x-2} 149 {z} minecraft:water"
            yield f"cmd summon {kind} {x}.5 150 {z}.5 {{OnGround:1b,PersistenceRequired:1b}}"
        yield "# @shared check"
        # A sprint temporarily unfreezes the server. A step keeps the first
        # selection observable even if the fish immediately flops off the floor.
        yield "cmd tick step 1"
        for kind, x, z in pens:
            yield f"# @case {kind} find-water check"
            yield (rf"await-cmd 5 goals {re.escape(kind)} .*last={x-2},149,{z} "
                   rf".*running=\[(?:[^,\]]+,)*find_water[,\]] && moddedmc goals {kind}")
        yield "# @shared cleanup"
        yield "cmd tick unfreeze"


def family_checks(policy, families):
    # A nearer adult of the same carrier must lose to the actual species.
    # Keep every family for the restart so a first-tick-only goal cannot pass.
    yield "# @shared setup"
    yield "cmd clear keeper"
    yield "cmd gamemode creative keeper"
    # A predator may otherwise eat its own decoy or one in a neighboring pen.
    yield "cmd team add families"
    for i, kind in enumerate(families):
        if not (carrier := policy[kind].get("carrier")):
            raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
        x = 16 * (i + 1)
        yield from [
            f"# {kind} follows its own species.",
            f"# @case {kind} follow_parent setup",
            f"cmd tp keeper {x+8}.5 152 1.5",
            f"await-cmd 45 ^Test passed && execute if loaded {x+8} 152 8",
            f"cmd fill {x} 151 0 {x+15} 151 15 minecraft:stone",
            f"cmd fill {x} 152 0 {x+15} 166 15 minecraft:air",
            f'cmd summon {kind} {x+14}.5 152 8.5 {{NoAI:1b,PersistenceRequired:1b,Team:"families",Tags:["parent{i}"]}}',
            f'cmd summon {carrier} {x+3}.5 152 8.5 {{NoAI:1b,PersistenceRequired:1b,Team:"families",Tags:["decoy{i}"]}}',
            f'cmd summon {kind} {x+7}.5 152 8.5 {{Age:-24000,PersistenceRequired:1b,Team:"families",Tags:["young{i}"]}}',
            f'await-cmd 5 ^Test passed && execute if entity @e[tag=parent{i},type={kind}] '
            f'if entity @e[tag=decoy{i}]',
            f"# @case {kind} follow_parent check",
            f'await-cmd 10 ^Test passed && execute if entity @e[tag=young{i},type={kind},'
            f'x={x+14}.5,y=152,z=8.5,distance=..3.5]',
        ]
    yield from ["# @shared reload", "cmd save-all flush", "await 20 Saved the game", "bot quit", "stop", "start",
                "botstart keeper", r"await 30 \[bot\] joined as keeper", "cmd gamemode creative keeper"]
    for i, kind in enumerate(families):
        x = 16 * (i + 1)
        yield from [
            f"# {kind} follows in the opposite direction after reload.",
            f"# @case {kind} follow_parent reload",
            f"cmd tp keeper {x+8}.5 152 1.5",
            f"await-cmd 45 ^Test passed && execute if entity @e[tag=young{i},type={kind}] "
            f"if entity @e[tag=parent{i},type={kind}] if entity @e[tag=decoy{i}]",
            f"cmd tp @e[tag=parent{i}] {x+1}.5 152 8.5",
            f"cmd tp @e[tag=decoy{i}] {x+12}.5 152 8.5",
            f"cmd tp @e[tag=young{i}] {x+8}.5 152 8.5",
            f"await-cmd 10 ^Test passed && execute if entity @e[tag=young{i},type={kind},"
            f"x={x+1}.5,y=152,z=8.5,distance=..3.5]",
        ]


def juvenile_checks(kinds):
    # The host fixture isolates the adult boundary. A live species may also wander.
    yield "# @shared setup"
    yield "cmd clear keeper"
    yield "cmd gamemode creative keeper"
    for kind in kinds:
        yield from [
            f"# {kind} can flee as a juvenile.",
            f"# @case {kind} baby_escape_danger setup",
            f'cmd summon {kind} 8.5 152 8.5 {{Age:-24000,Tags:["calf"]}}',
            f'await-cmd 5 ^Test passed && execute if entity @e[tag=calf,type={kind}]',
            r"await-cmd 5 following entity data: -\d+$ && data get entity @e[tag=calf,limit=1] Age",
            f"# @case {kind} baby_escape_danger check",
            "cmd damage @e[tag=calf,limit=1] 1 minecraft:in_fire",
            "await 5 Applied 1 damage",
            "await-cmd 6 ^Test passed && execute positioned 8.5 152 8.5 if entity @e[tag=calf,distance=1.5..]",
            f"# @case {kind} baby_escape_danger cleanup",
            "cmd kill @e[tag=calf]",
            "await-cmd 5 ^Test passed && execute unless entity @e[tag=calf]",
        ]


def lure_checks(policy, chosen, *, client):
    """Use each release food in both harnesses, alternating the player's hand."""
    player = "TestClient" if client else "keeper"
    count = 0
    for kind, rows in sorted(chosen.items()):
        for row in rows:
            for item in row["sdk"].get("tempt", []):
                if client and not (carrier := policy[kind].get("carrier")):
                    raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
                hand, slot = ("offhand", -106) if count % 2 else ("mainhand", 0)
                tag = f"tempt{count}"
                number = 3500 + count
                uuid = f"UUID:[I;0,0,0,{number}]," if client else ""
                yield f"# {kind} approaches {item} in the {hand}."
                if not client:
                    yield f"# @case {kind} lure/{item} setup"
                yield f"cmd clear {player}"
                yield ('client camera {"pos":[8.5,152,3.5],"yaw":0,"pitch":0}' if client
                       else "cmd tp keeper 8.5 152 3.5 0 0")
                yield f"cmd item replace entity {player} weapon.{hand} with {item}"
                inventory = f"data get entity {player} Inventory[{{Slot:{slot}b}}].id"
                held = f'following entity data: "{re.escape(item)}"$'
                if client:
                    yield f"cmd {inventory}"
                    yield f"expect {held}"
                else:
                    yield f"await-cmd 5 {held} && {inventory}"
                yield f'cmd summon {kind} 8.5 152 11.5 {{{uuid}PersistenceRequired:1b,Tags:["{tag}"]}}'
                if not client:
                    yield f"# @case {kind} lure/{item} check"
                # Turning quickly scares some species. Otherwise require a
                # second approach to distinguish pursuit from wandering.
                for z in ([3.5] if row["sdk"]["can_scare"] else [3.5, 13.5]):
                    if z == 13.5:
                        yield ('client camera {"pos":[8.5,152,13.5],"yaw":180,"pitch":0}' if client
                               else "cmd tp keeper 8.5 152 13.5 180 0")
                    check = (f'execute if entity @e[tag={tag},x=8.5,y=152,z={z},'
                             f'distance=..4.5,type={kind}]')
                    if client:
                        yield 'client-step 100 wait_ticks {"ticks":100}'
                        yield f"cmd {check}"
                        yield "expect ^Test passed"
                        bounds = dict(entity=f"00000000-0000-0000-0000-{number:012x}",
                                      expected=dict(logical_type=kind, carrier_type=carrier))
                        yield "client entity_bounds " + json.dumps(bounds, separators=(",", ":"))
                    else:
                        yield f"await-cmd 10 ^Test passed && {check}"
                if not client:
                    yield f"# @case {kind} lure/{item} cleanup"
                yield f"cmd kill @e[tag={tag}]"
                if client:
                    yield 'client-step 24 wait_ticks {"ticks":24}'
                    yield f"cmd execute unless entity @e[tag={tag}]"
                    yield "expect ^Test passed"
                else:
                    yield f"await-cmd 5 ^Test passed && execute unless entity @e[tag={tag}]"
                count += 1


def client_scenario(policy):
    chosen = {kind: case["goals"] for kind, case in policy.items()}
    checks = list(lure_checks(policy, chosen, client=True))
    if not checks:
        raise ValueError("no selected temptation goal for a client check")
    lines = ["seed 12345", "area 0 149 0 15 166 15", "properties gamemode=creative",
             "gamerules deterministic", "start", "cmd difficulty normal", "cmd time set midnight",
             "cmd fill 0 151 0 15 151 15 minecraft:stone", "cmd fill 0 152 0 15 166 15 minecraft:air",
             "client join", 'client wait_resource_pack {"required":true,"timeout_ms":60000}',
             'client camera {"pos":[8.5,152,3.5],"yaw":0,"pitch":0}', "client wait_chunks",
             "cmd gamemode survival TestClient", *checks, "client assert_no_render_errors", "stop"]
    return ("\n".join(lines) + "\n").encode()


def scenario(package, policy, chosen=None):
    """Exercise the selected movement goals on a fresh player and world."""
    if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package name")
    if chosen is None:
        chosen = {kind: case["goals"] for kind, case in policy.items()}
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", "cmd time set midnight",
             "botstart keeper", r"await 30 \[bot\] joined as keeper", "cmd gamemode creative keeper",
             "cmd tp keeper 8.5 152 4.5 0 0", r"await 30 \[bot\] teleported to .*8\.5.*152\.0.*4\.5",
             "await-cmd 30 ^Test passed$ && execute if loaded 8 152 11",
             "cmd fill 0 151 0 15 151 15 minecraft:stone", "cmd fill 0 152 0 15 166 15 minecraft:air",
             "cmd gamemode survival keeper"]
    custom = list(adapter_checks(policy, chosen))
    lines.extend(custom)
    lures = list(lure_checks(policy, chosen, client=False))
    lines.extend(lures)
    juveniles = [key for key, rows in sorted(chosen.items())
                 if any(r["sdk"].get("navigation") == "BABY_ESCAPE_DANGER" for r in rows)]
    if juveniles:
        lines.extend(juvenile_checks(juveniles))
    families = [key for key, rows in sorted(chosen.items())
                if any(r["sdk"].get("navigation") == "FOLLOW_PARENT" for r in rows)]
    if families:
        lines.extend(family_checks(policy, families))
    water = [key for key, rows in sorted(chosen.items())
             if any(r["sdk"].get("native") == "TryFindWater" for r in rows)]
    if water:
        lines.extend(water_checks(water))
    elif not lures and not juveniles and not families and not custom:
        raise ValueError("no selected temptation, juvenile escape, parent or water goal to test")
    lines.extend(["# @shared cleanup", r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop"])
    return ("\n".join(lines) + "\n").encode()
