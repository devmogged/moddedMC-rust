"""Generate same-ID hand, slot and drop cases for a custom-data payload."""

import json
import re


def compound(value):
    """Accept bounded TOML compounds, not executable SNBT snippets."""
    def valid(obj, depth):
        if isinstance(obj, dict):
            return (depth < 5 and 1 <= len(obj) <= 16
                    and all(isinstance(k, str) and re.fullmatch(r"[a-zA-Z0-9_.:/-]{1,128}", k)
                            and valid(v, depth + 1) for k, v in obj.items()))
        if isinstance(obj, str):
            return re.fullmatch(r"[a-zA-Z0-9_.:/-]{1,256}", obj)
        return type(obj) is int and -(2**31) <= obj < 2**31

    if not isinstance(value, dict) or not valid(value, 0):
        raise ValueError("expected a custom data compound with strings and integers")
    text = json.dumps(value, separators=(",", ":"), sort_keys=True)
    if len(text) > 1024:
        raise ValueError("custom data exceeds 1024 characters")
    return text


def carried_cases(row):
    """Expand a validated cell transition into ordinary port_recovery fixtures."""
    if (set(row) != {"name", "mods", "prepare", "trigger", "cells", "carried_result"}
            or not isinstance(row["name"], str)
            or any(not isinstance(row[k], str) or not row[k].strip() for k in ("prepare", "trigger"))):
        raise ValueError("expected a carried result, setup, trigger and cell observations")
    cfg = row["carried_result"]
    if not isinstance(cfg, dict) or set(cfg) - {"offhand"} != {"item", "source", "field", "value", "modes"}:
        raise ValueError("expected a carried item, source data, new field, value and payout modes")
    item, source, field, value, modes = (cfg[k] for k in ("item", "source", "field", "value", "modes"))
    offhand = cfg.get("offhand", False)
    if type(offhand) is not bool:
        raise ValueError("expected a boolean offhand flag")
    hand, index, payout = ("weapon.offhand", -106, 0) if offhand else ("hotbar.0", 0, 1)
    # A stack in the offhand leaves all 36 ordinary slots available.
    filler = 64 * (36 if offhand else 35)
    initial = compound(source)
    if (not isinstance(item, str) or item in ("minecraft:air", "minecraft:cobblestone")
            or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", item)
            or not isinstance(field, str) or field in source
            or not isinstance(modes, list) or not modes
            or not all(mode in ("hand", "inventory", "overflow") for mode in modes)
            or len(set(modes)) != len(modes)):
        raise ValueError("invalid carried result item, new field or modes")
    final = compound({**source, field: value})
    x, y, z = row["cells"][0]["pos"]
    load = (f"cmd forceload add {x} {z}\n"
            f"await-cmd 30 ^Test passed$ && execute if loaded {x} {y} {z}")
    near = f"type=minecraft:item,x={x},y={y},z={z},distance=..6"
    none = f"unless entity @e[{near}]"

    def stack(count, data):
        return f'id:"{item}",count:{count},components:{{"minecraft:custom_data":{data}}}'

    def slot(index, count, data):
        check = f"if data entity tester Inventory[{{Slot:{index}b,{stack(count, data)}}}]"
        # NBT subset matching alone would also accept an already filled input.
        if data == initial:
            check += f' unless data entity tester Inventory[{{Slot:{index}b}}].components."minecraft:custom_data"."{field}"'
        return check

    def observe(label, *checks):
        # Each phase must see its own reply, not a delayed retry of an earlier query.
        key = f"moddedmc:carried-{label}"
        return (f"await-cmd 15 ^Storage {key} has the following contents: && "
                f"execute {' '.join(checks)} run data get storage {key}")

    one = r"await-cmd 20 ^Test passed\. Count: 1$ && execute if entity "
    dropped = f'if entity @e[{near},nbt={{Item:{{{stack(1, final)}}}}}]'
    for mode in modes:
        count = 1 if mode == "hand" else 2
        overflow = mode == "overflow"
        items = [dict(item=item, before=count, after=1 if overflow else count)]
        give = f"cmd item replace entity tester {hand} with {item}[minecraft:custom_data={initial}] {count}"
        if overflow:
            give += f"\ncmd give tester minecraft:cobblestone {filler}"
            items.append(dict(item="minecraft:cobblestone", before=filler, after=filler))
        ready = observe("ready", slot(index, count, initial), none)
        checks = [slot(index, 1, final if mode == "hand" else initial)]
        if mode == "inventory":
            checks.append(slot(payout, 1, final))
        done = observe("done", *checks, dropped if overflow else none)
        if overflow:
            done += f"\n{one}@e[{near}]"
        yield dict(name=f"{row['name']}-{mode}", mods=row["mods"], cells=row["cells"],
                   player_items=items, drop=overflow, load=load,
                   prepare=f"{row['prepare'].strip()}\n{give}\n{ready}",
                   trigger=f"bot hotbar 0\n{ready}\n{row['trigger'].strip()}",
                   before=ready, after=done, success=done)
