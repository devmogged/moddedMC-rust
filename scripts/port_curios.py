"""Compile tag-only Curios layouts into joint Survival and restart checks."""

import json
from collections import defaultdict
from pathlib import Path

from port_crafting import item, opening

PRESETS = Path(__file__).resolve().parents[1] / "mods/curios/resources/data/curios/curios/slots"


def addition(name, value):
    """Only unconditional size additions or cosmetics on a known preset."""
    parts = name.split("/")
    if (len(parts) != 4 or parts[1:3] != ["curios", "slots"]
            or not (PRESETS / parts[-1]).is_file()
            or value.keys() - {"operation", "size", "render_toggle", "add_cosmetic"}
            or type(value.get("add_cosmetic", False)) is not bool
            or type(value.get("render_toggle", False)) is not bool):
        return False
    if "operation" not in value and "size" not in value:
        return value.get("add_cosmetic") is True
    return (isinstance(value.get("operation"), str) and value["operation"].lower() == "add"
            and type(value.get("size")) is int and 1 <= value["size"] < 48)


def preset(slot):
    path = PRESETS / f"{slot}.json"
    if path.is_file():
        value = json.loads(path.read_bytes())
        if (not value.keys() - {"order", "icon", "validators"}
                and value.get("validators", ["curios:tag"]) == ["curios:tag"]
                and type(value.get("order")) is int):
            return value["order"]
    raise ValueError(f"review Curios preset {slot}")


def layout(sources):
    groups = defaultdict(list)
    sizes = defaultdict(lambda: 1)
    cosmetics = set()
    defined = set()
    assignments = {}
    for package, release, names in sources:
        declarations = [name for name in names if "/curios/entities/" in name]
        definitions = [name for name in names if "/curios/slots/" in name]
        expected = {name for name in release.data if name.split("/")[1] == "curios"
                    or name.startswith("curios/tags/item/")}
        if not declarations or set(names) != expected:
            raise ValueError(f"select all player declarations, slot additions and Curios item tags for {package}")
        slots = {slot for name in declarations for slot in release.data[name][0]["slots"]}
        tags = {f"curios/tags/item/{slot}.json" for slot in slots}
        if expected != tags.union(declarations, definitions):
            raise ValueError(f"missing or unrelated Curios tag in {package}")
        for name in definitions:
            value = release.data[name][0]
            slot = Path(name).stem
            if slot not in slots or not addition(name, value) or name in defined:
                raise ValueError(f"review Curios slot addition {name}")
            defined.add(name)
            sizes[slot] += value.get("size", 0)
            if value.get("add_cosmetic"):
                cosmetics.add(slot)
        for slot in sorted(slots):
            values = release.data[f"curios/tags/item/{slot}.json"][0]["values"]
            if not values:
                raise ValueError(f"empty accessory tag {slot}")
            for entry in values:
                name = item(entry)
                if name in assignments:
                    raise ValueError(f"ambiguous or repeated accessory {name}")
                assignments[name] = slot
                groups[slot].append(name)
    if "curio" in groups and len(groups) > 1:
        raise ValueError("the universal curio tag can match multiple slots")
    if len(assignments) > 4096:
        raise ValueError("more than 4096 accessory cases")
    rounds = defaultdict(list)
    offset = 0
    for slot in sorted(groups, key=lambda key: (preset(key), key)):
        for index, name in enumerate(groups[slot]):
            batch, position = divmod(index, sizes[slot])
            case = {"slot": slot, "item": name, "index": offset + position}
            rounds[batch].append(case)
            if slot in cosmetics:
                rounds[batch].append(dict(case, cosmetic=True))
        offset += sizes[slot]
    if offset > 48:
        raise ValueError("multiple Curios pages require a reviewed scenario")
    return ((offset + bool(cosmetics) + 8) // 9) * 9, list(rounds.values())


def batches(cases):
    for cosmetic in (False, True):
        layer = [case for case in cases if case.get("cosmetic", False) == cosmetic]
        for first in range(0, len(layer), 27):
            yield cosmetic, layer[first:first + 27]


def marked(case):
    # Reuse the modifier id to exercise the slot and index suffixes.
    layer = "cosmetic:1b," if case.get("cosmetic") else ""
    slot = json.dumps(case["slot"])
    return ('[minecraft:custom_data={' + layer + '"curios:attribute_modifiers":['
            '{type:"minecraft:luck",id:"moddedmc:wear_probe",amount:1.0d,operation:"add_value",slot:'
            + slot + '}]}]')


def effect(count):
    return f"await-cmd 8 is {count}$ && attribute crafter minecraft:luck get"


def scenario(package, release, names, extra=()):
    sources = [(package, release, names), *extra]
    packages = ["curios", *(name for name, _, _ in sources)]
    if len(set(packages)) != len(packages):
        raise ValueError("duplicate Curios package")
    menu, rounds = layout(sources)
    start = opening(packages)
    lines = [*start, "cmd gamemode survival crafter", "cmd clear crafter", effect(0)]
    show = ["bot action curios:open_curios pressed",
            f"bot expect inventory-within 5 menu {menu + 36}",
            f"await 6 expect inventory ok menu {menu + 36}$"]
    switch = [f"bot expect inventory-within 5 slot {menu - 1} minecraft:ink_sac 1",
              f"await 6 expect inventory ok slot {menu - 1} ink_sac 1",
              f"bot inventory-click {menu - 1} left",
              f"bot expect inventory-within 5 slot {menu - 1} minecraft:glow_ink_sac 1",
              f"await 6 expect inventory ok slot {menu - 1} glow_ink_sac 1"]
    for number, cases in enumerate(rounds):
        equipped = 0
        # Stage distinct IDs together. A return from the wrong physical slot must
        # fail its own ID check, even if every stack uses the same vanilla carrier.
        for cosmetic, batch in batches(cases):
            for i, case in enumerate(batch):
                name = case["item"]
                lines.extend([f"# {case['slot']} {name}",
                              f"cmd item replace entity crafter inventory.{i} with {name}{marked(case)}",
                              f"await-cmd 5 Found 1 matching item && clear crafter {name} 0"])
            lines.extend(show)
            if cosmetic:
                lines.extend(switch)
            for i, case in enumerate(batch):
                if not cosmetic:
                    equipped += 1
                lines.extend([f"bot inventory-click {menu + i} shift-left",
                              f"await-cmd 5 No items were found on player crafter && clear crafter {case['item']} 0",
                              effect(equipped)])
            lines.append("bot inventory-close")
        if number == 0:
            lines.extend(["bot quit", "stop", *start[1:], effect(equipped)])
            for case in cases:
                lines.append(f"await-cmd 5 No items were found on player crafter && clear crafter {case['item']} 0")
        for cosmetic, batch in batches(cases):
            lines.extend(show)
            if cosmetic:
                lines.extend(switch)
            for case in batch:
                if not cosmetic:
                    equipped -= 1
                lines.extend([f"bot inventory-click {case['index']} shift-left",
                              f"await-cmd 5 Found 1 matching item && clear crafter {case['item']} 0",
                              effect(equipped)])
                if cosmetic:
                    lines.append('await-cmd 5 ^Test passed && execute if data entity crafter Inventory'
                                 '[{id:"' + case["item"] + '",components:{"minecraft:custom_data":{cosmetic:1b}}}]')
            lines.extend(["bot inventory-close", "cmd clear crafter"])
    lines.extend(["bot quit", "stop", r"reject-log (?i)panicked|\btrapped\b|failed to register|\[bot\] error"])
    return "\n".join(lines) + "\n", [case for cases in rounds for case in cases]
