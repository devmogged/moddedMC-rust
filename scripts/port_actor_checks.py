"""Generate staged hand-to-actor checks from local IDs, not executable JAR metadata."""

import re

ID = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
JOIN = r"""cmd forceload add 128 128
await-cmd 35 ^Test passed && execute if loaded 134 150 132
botstart tester
await 30 \[bot\] joined as tester"""
SETUP = f"""cmd difficulty peaceful
cmd gamerule minecraft:spawn_mobs false
{JOIN}
cmd fill 128 149 128 143 149 143 minecraft:stone
cmd fill 128 150 128 143 161 143 minecraft:air
cmd gamemode survival tester
cmd tp tester 134.5 150 132.5 0 55
await 10 \\[bot\\] teleported to
cmd clear tester
bot hotbar 0"""
ABSENT = "await-cmd 10 ^Test passed$ && execute unless entity @e[type={}]"
ONE = r"await-cmd 10 ^Test passed\. Count: 1$ && execute if entity @e[type="
FULL = "await-cmd 10 Found 2304 matching item && clear tester minecraft:cobblestone 0"


def equip(item, offhand, count):
    slot = "weapon.offhand" if offhand else "hotbar.0"
    return f"cmd item replace entity tester {slot} with {item}[minecraft:custom_data={{Marker:42}}] {count}"


def held(item, offhand, count):
    slot = -106 if offhand else 0
    match = f'Slot:{slot}b,id:"{item}",count:{count},components:{{"minecraft:custom_data":{{Marker:42}}}}'
    return (f"await-cmd 10 ^Test passed$ && execute if data entity tester Inventory[{{{match}}}]"
            f"\nawait-cmd 10 ^Found {count} matching item && clear tester {item} 0")


def actor_case(row):
    """Exercise a thrown item producing one typed entity, with a separate crash matrix."""
    actor = row["actor"]
    if (row.keys() != {"name", "mods", "actor"} or not isinstance(actor, dict)
            or actor.keys() - {"advancement"} != {"projectile", "result", "field", "variants"}):
        raise ValueError("expected a projectile, result, numeric field and variant map")
    projectile, result, field, variants = (actor[k] for k in ("projectile", "result", "field", "variants"))
    if (not isinstance(field, str) or not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_]{0,63}", field)
            or not isinstance(variants, dict) or not 1 <= len(variants) <= 16
            or not all(type(n) is int and -(2**31) <= n < 2**31 for n in variants.values())
            or len(set(variants.values())) != len(variants)):
        raise ValueError("invalid or duplicate actor variant")
    ids = [projectile, result, *variants]
    if "advancement" in actor:
        ids.append(actor["advancement"])
    if (not all(isinstance(v, str) and len(v) <= 256 and ID.fullmatch(v) for v in ids)
            or projectile == result or {"minecraft:air", "minecraft:cobblestone"} & variants.keys()):
        raise ValueError("invalid actor fixture ID")

    def spawned(value, selector=""):
        return ONE + f"{result}{selector},nbt={{{field}:{value}}}]"

    # The last variant is the offhand recovery case, including a nonzero value
    # for the common 0..N release enum. Full inventory prevents a fallback move.
    item, value = list(variants.items())[-1]
    missing = ABSENT.format(projectile)
    before = "\n".join([held(item, True, 2), FULL, missing, ABSENT.format(result)])
    after = "\n".join([held(item, True, 1), FULL, spawned(value), ONE + result + "]", missing])
    case = dict(name=row["name"], mods=row["mods"],
                prepare="\n".join([SETUP, "cmd give tester minecraft:cobblestone 2304", equip(item, True, 2),
                                   before, "bot quit"]),
                trigger="\n".join([JOIN, before, "bot look 0 55", "bot use-item off"]),
                success=after + "\nbot quit", before=JOIN + "\n" + before + "\nbot quit",
                after=JOIN + "\n" + after + "\nbot quit")

    gameplay = ["start", SETUP]
    for index, (item, value) in enumerate([*variants.items(), (item, value)]):
        creative = index == len(variants)
        offhand = index % 2 == 1
        count = 2 if creative or index else 1
        if creative:
            gameplay.append("cmd gamemode creative tester")
        gameplay.extend(["cmd clear tester", equip(item, offhand, count), held(item, offhand, count),
                         "bot look 0 55", "bot use-item off" if offhand else "bot use-item main",
                         spawned(value, ",tag=!port_checked"), missing,
                         held(item, offhand, count if creative else 1) if count == 2 else
                         f"await-cmd 10 No items were found on player tester && clear tester {item} 0",
                         f"cmd tag @e[type={result}] add port_checked",
                         f"await-cmd 10 ^Test passed$ && execute unless entity @e[type={result},tag=!port_checked]"])
    if advancement := actor.get("advancement"):
        gameplay.append(f"await-cmd 10 ^Test passed && execute if entity @a[name=tester,advancements={{{advancement}=true}}]")
    gameplay.extend([rf"await-cmd 10 ^Test passed\. Count: {len(variants)+1}$ && execute if entity @e[type={result}]",
                     r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop"])
    return case, gameplay
