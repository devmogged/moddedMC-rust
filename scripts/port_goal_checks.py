"""Generate live movement checks for reviewed logical species."""

import re


def cases(policy, chosen):
    """Keep just the reviewed goals that have an observable movement check."""
    result = {}
    for kind, rows in chosen.items():
        goals = []
        for row in rows:
            sdk = row["sdk"]
            if (sdk.get("tempt") or sdk.get("navigation") in {"BABY_ESCAPE_DANGER", "FOLLOW_PARENT"}
                    or sdk.get("native") == "TryFindWater"):
                goals.append({"sdk": sdk})
        if goals:
            result[kind] = dict(carrier=policy[kind].get("carrier"), goals=goals)
    return result


def water_checks(policy, kinds):
    # Grounded fish can flop before their next AI turn. Inspect the first
    # requested target while frozen, before the command can be overwritten.
    yield "cmd gamemode creative keeper"
    for start in range(0, len(kinds), 16):
        base = 1024 + start * 4
        pens = [(kind, base + 7 + i % 4 * 16, 1031 + i // 4 * 16)
                for i, kind in enumerate(kinds[start:start+16])]
        yield f"cmd tp keeper {base+32}.5 151 1056.5"
        for _, x, z in pens:
            yield f"await-cmd 45 ^Test passed && execute if loaded {x} 149 {z}"
        yield f"cmd fill {base} 148 1024 {base+63} 149 1087 minecraft:stone"
        yield f"cmd fill {base} 150 1024 {base+63} 156 1087 minecraft:air"
        yield "cmd tick freeze"
        yield "await 10 The game is frozen"
        for kind, x, z in pens:
            if not (carrier := policy[kind].get("carrier")):
                raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
            yield f"cmd setblock {x-2} 149 {z} minecraft:water"
            yield (f'cmd summon {carrier} {x}.5 150 {z}.5 {{OnGround:1b,PersistenceRequired:1b,'
                   f'data:{{moddedmc:{{mob:"{kind}"}}}}}}')
        yield "cmd tick sprint 1t"
        yield r"await 180 commands\.tick\.sprint\.report|The sprint ended|The sprint finished|Finished sprinting"
        for kind, x, z in pens:
            yield (rf"await-cmd 5 goals {re.escape(kind)} .*last={x-2},149,{z} "
                   rf".*running=\[(?:[^,\]]+,)*find_water[,\]] && moddedmc goals {kind}")
        yield "cmd tick unfreeze"


def family_checks(policy, families):
    # A nearer adult of the same carrier must lose to the actual species.
    # Keep every family for the restart so a first-tick-only goal cannot pass.
    yield "cmd clear keeper"
    yield "cmd gamemode creative keeper"
    for i, kind in enumerate(families):
        if not (carrier := policy[kind].get("carrier")):
            raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
        x = 16 * (i + 1)
        identity = f'data:{{moddedmc:{{mob:"{kind}"}}}}'
        yield from [
            f"# {kind} follows its own species.",
            f"cmd tp keeper {x+8}.5 152 1.5",
            f"await-cmd 45 ^Test passed && execute if loaded {x+8} 152 8",
            f"cmd fill {x} 151 0 {x+15} 151 15 minecraft:stone",
            f"cmd fill {x} 152 0 {x+15} 166 15 minecraft:air",
            f'cmd summon {carrier} {x+14}.5 152 8.5 {{NoAI:1b,PersistenceRequired:1b,Tags:["parent{i}"],{identity}}}',
            f'cmd summon {carrier} {x+3}.5 152 8.5 {{NoAI:1b,PersistenceRequired:1b,Tags:["decoy{i}"]}}',
            f'cmd summon {carrier} {x+7}.5 152 8.5 {{Age:-24000,PersistenceRequired:1b,Tags:["young{i}"],{identity}}}',
            f'await-cmd 5 ^Test passed && execute if entity @e[tag=parent{i},nbt={{{identity}}}] '
            f'if entity @e[tag=decoy{i}]',
            f'await-cmd 10 ^Test passed && execute if entity @e[tag=young{i},nbt={{{identity}}},'
            f'x={x+14}.5,y=152,z=8.5,distance=..3.5]',
        ]
    yield from ["cmd save-all flush", "await 20 Saved the game", "bot quit", "stop", "start",
                "botstart keeper", r"await 30 \[bot\] joined as keeper", "cmd gamemode creative keeper"]
    for i, kind in enumerate(families):
        x = 16 * (i + 1)
        identity = f'data:{{moddedmc:{{mob:"{kind}"}}}}'
        yield from [
            f"# {kind} follows in the opposite direction after reload.",
            f"cmd tp keeper {x+8}.5 152 1.5",
            f"await-cmd 45 ^Test passed && execute if entity @e[tag=young{i},nbt={{{identity}}}] "
            f"if entity @e[tag=parent{i},nbt={{{identity}}}] if entity @e[tag=decoy{i}]",
            f"cmd tp @e[tag=parent{i}] {x+1}.5 152 8.5",
            f"cmd tp @e[tag=decoy{i}] {x+12}.5 152 8.5",
            f"cmd tp @e[tag=young{i}] {x+8}.5 152 8.5",
            f"await-cmd 10 ^Test passed && execute if entity @e[tag=young{i},nbt={{{identity}}},"
            f"x={x+1}.5,y=152,z=8.5,distance=..3.5]",
        ]


def juvenile_checks(policy, kinds):
    # The host fixture isolates the adult boundary. A live species may also wander.
    yield "cmd clear keeper"
    yield "cmd gamemode creative keeper"
    for kind in kinds:
        if not (carrier := policy[kind].get("carrier")):
            raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
        identity = f'data:{{moddedmc:{{mob:"{kind}"}}}}'
        yield from [
            f"# {kind} can flee as a juvenile.",
            f'cmd summon {carrier} 8.5 152 8.5 {{Age:-24000,Tags:["calf"],{identity}}}',
            f'await-cmd 5 ^Test passed && execute if entity @e[tag=calf,nbt={{{identity}}}]',
            r"await-cmd 5 following entity data: -\d+$ && data get entity @e[tag=calf,limit=1] Age",
            "cmd damage @e[tag=calf,limit=1] 1 minecraft:in_fire",
            "await 5 Applied 1 damage",
            "await-cmd 6 ^Test passed && execute positioned 8.5 152 8.5 if entity @e[tag=calf,distance=1.5..]",
            "cmd kill @e[tag=calf]",
            "await-cmd 5 ^Test passed && execute unless entity @e[tag=calf]",
        ]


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
    # Make the player cross the arena twice. Measure center distance with
    # room for the collision box of a five-block-wide mob.
    count = 0
    for kind, rows in sorted(chosen.items()):
        for row in rows:
            for item in row["sdk"].get("tempt", []):
                if not (carrier := policy[kind].get("carrier")):
                    raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
                tag = f"tempt{count}"
                hand, slot = ("offhand", -106) if count % 2 else ("mainhand", 0)
                lines.extend([f"# {kind} approaches {item} in the {hand}.", "cmd clear keeper",
                              "cmd tp keeper 8.5 152 3.5 0 0",
                              f"cmd item replace entity keeper weapon.{hand} with {item}",
                              f'await-cmd 5 following entity data: "{re.escape(item)}"$ && '
                              f'data get entity keeper Inventory[{{Slot:{slot}b}}].id',
                              f'cmd summon {carrier} 8.5 152 11.5 '
                              f'{{PersistenceRequired:1b,Tags:["{tag}"],data:{{moddedmc:{{mob:"{kind}"}}}}}}'])
                verify = f'await-cmd 10 ^Test passed && execute if entity @e[tag={tag},x=8.5,y=152,'
                close = f'distance=..4.5,nbt={{data:{{moddedmc:{{mob:"{kind}"}}}}}}]'
                lines.append(f"{verify}z=3.5,{close}")
                if not row["sdk"]["can_scare"]:
                    lines.extend(["cmd tp keeper 8.5 152 13.5 180 0", f"{verify}z=13.5,{close}"])
                lines.extend([f"cmd kill @e[tag={tag}]",
                              f"await-cmd 5 ^Test passed && execute unless entity @e[tag={tag}]"])
                count += 1
    juveniles = [key for key, rows in sorted(chosen.items())
                 if any(r["sdk"].get("navigation") == "BABY_ESCAPE_DANGER" for r in rows)]
    if juveniles:
        lines.extend(juvenile_checks(policy, juveniles))
    families = [key for key, rows in sorted(chosen.items())
                if any(r["sdk"].get("navigation") == "FOLLOW_PARENT" for r in rows)]
    if families:
        lines.extend(family_checks(policy, families))
    water = [key for key, rows in sorted(chosen.items())
             if any(r["sdk"].get("native") == "TryFindWater" for r in rows)]
    if water:
        lines.extend(water_checks(policy, water))
    elif not count and not juveniles and not families:
        raise ValueError("no selected temptation, juvenile escape, parent or water goal to test")
    lines.extend([r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop"])
    return ("\n".join(lines) + "\n").encode()
