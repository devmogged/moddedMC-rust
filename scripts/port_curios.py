"""Compile Curios layouts and reviewed slot-grant calls into Survival and restart checks."""

import argparse
import json
import os
import re
from collections import defaultdict
from pathlib import Path

from port_crafting import item, opening

ROOT = Path(__file__).resolve().parents[1]
PRESETS = ROOT / "mods/curios/resources/data/curios/curios/slots"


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


def grants(jar, setter):
    """Only interpret a helper reviewed by the caller as an additive slot grant."""
    from port_items import Registrations, literal_setters, method_groups
    from port_jar import Release

    owner, sep, name = setter.rpartition(".")
    if not sep or not owner or not name:
        raise ValueError("expected the reviewed internal/class/name.method")
    reg = Registrations()
    release = Release(jar, reg)
    found, skipped = literal_setters(next(method_groups([reg])), owner, name)
    tags = {Path(path).stem: data[0].get("values", []) for path, data in release.data.items()
            if re.fullmatch(r"curios/tags/item/[a-z0-9_.-]+\.json", path) and isinstance(data[0], dict)}
    supported = {}
    for key, row in sorted(found.items()):
        target, count = row["arguments"]
        sources = [slot for slot, values in tags.items() if isinstance(values, list) and key in values]
        if (len(sources) != 1 or sources[0] in ("curio", target) or target not in tags
                or not re.fullmatch(r"[a-z0-9_.-]+", target) or count < 1):
            skipped[key] = "review slot tags or non-positive grant"
            continue
        # The caller owns the item class and any other components. This fragment
        # can be merged into a reviewed native stack without granting an item.
        modifier = {"type": f"curios:{target}", "id": item(key), "amount": count, "operation": "add_value"}
        supported[key] = dict(row, source=sources[0], modifier=modifier)
    return dict(sha256=release.sha256, grants=supported, skipped=skipped)


def grant_probe(count, path, overflow):
    """Exercise a grant on stand-ins, even if the provider has no native package yet."""
    if not 1 <= count <= 7:
        raise ValueError("slot probe needs one to seven granted slots on a single row")
    fixture = ROOT / "tests/fixtures/curios-grants.json"
    try:
        relative = Path(os.path.relpath(fixture, path.parent)).as_posix()
    except ValueError as error:
        raise ValueError("write the probe on the same drive as the test fixtures") from error
    boot = ["start", "await 30 moddedmc: loaded curios", "botstart tester", r"await 20 \[bot\] joined as tester"]
    menu = ["bot action curios:open_curios pressed", "bot expect inventory-within 6 menu 45",
            "await 8 expect inventory ok menu 45$"]

    def luck(n):
        return f"await-cmd 10 is {n}$ && attribute tester minecraft:luck get"

    def check_slot(index):
        return [f"bot expect inventory-within 6 slot {index} minecraft:emerald 1",
                f"await 10 expect inventory ok slot {index} emerald 1"]

    def stack(slot, name, entry):
        return (f'cmd item replace entity tester hotbar.{slot} with minecraft:{name}'
                f'[minecraft:custom_data={{probe:{slot},"curios:attribute_modifiers":[{{{entry}}}]}}]')

    lines = ["# Generated Curios capacity probe using stand-ins for a provider and its accessories.",
             "mods target/mods/curios.mmc", "datapack tests/fixtures/curios-test-slots curios-test-slots",
             f"config-file {relative} curios/curios.json", *boot, "cmd difficulty peaceful",
             "cmd gamemode survival tester",
             stack(0, "diamond", f'type:"curios:charm",id:"example:grant",amount:{count}.0d,'
                   'operation:"add_value",slot:"back"')]
    for i in range(1, count + 1):
        lines.append(stack(i, "emerald", 'type:"minecraft:luck",id:"example:probe",amount:1.0d,'
                           'operation:"add_value",slot:{id:"charm",size:0}'))
    staged = f"await-cmd 10 Found {count+1} matching item && clear tester minecraft:emerald 0"
    lines += [f"cmd item replace entity tester hotbar.{count+1} with minecraft:emerald", staged, *menu,
              "bot inventory-click 37 shift-left", "bot inventory-click 36 shift-left",
              "bot expect inventory-within 6 slot 8 minecraft:ink_sac 1", "await 10 expect inventory ok slot 8 ink_sac 1",
              staged]
    for i in range(1, count + 1):
        lines += [f"bot inventory-click {36+i} shift-left", luck(i)]
    lines += [f"bot inventory-click {37+count} shift-left", *check_slot(count), "bot inventory-close",
              "await-cmd 5 Found 1 matching item && clear tester minecraft:emerald 0", "cmd clear tester minecraft:emerald"]
    full = "await-cmd 10 Found 2240 matching item && clear tester minecraft:cobblestone 0"
    if overflow:
        lines += ["cmd forceload add 1024 1024", "await-cmd 30 ^Test passed$ && execute if loaded 1025 299 1025",
                  "cmd fill 1024 299 1024 1030 299 1030 minecraft:quartz_block", "cmd tp tester 1025.5 300 1025.5",
                  "cmd give tester minecraft:cobblestone 2240", full]
    else:
        lines += ["botstart other", r"await 20 \[bot\] joined as other", "botselect other",
                  "cmd item replace entity other hotbar.1 with minecraft:emerald",
                  "await-cmd 5 Found 1 matching item && clear other minecraft:emerald 0",
                  *menu, "bot inventory-click 37 shift-left", "bot inventory-close",
                  "await-cmd 5 Found 1 matching item && clear other minecraft:emerald 0",
                  "bot quit", "botselect tester"]
    crash = "host_after_drop_entity_persist"
    lines += ["cmd save-all flush", "await 30 Saved the game", "bot quit", "stop", "",
              f"start-crash {crash}" if overflow else "start", *boot[1:], luck(count),
              "bot action curios:open_curios pressed", *check_slot(count), "bot inventory-click 0 shift-left"]
    removed = [luck(0), "await-cmd 10 Found 1 matching item && clear tester minecraft:diamond 0"]
    if overflow:
        lines += ["await-crash", f"expect injected process termination at {crash}"]
        for _ in range(2):
            lines += ["", *boot, rf"await-cmd 15 ^Test passed\. Count: {count}$ && execute if entity "
                      '@e[type=minecraft:item,x=1025,y=300,z=1025,distance=..6,nbt={Item:{id:"minecraft:emerald",count:1}}]',
                      *removed, full, "await-cmd 10 No items were found && clear tester minecraft:emerald 0",
                      "bot quit", "stop"]
    else:
        lines += [*removed, f"await-cmd 10 Found {count} matching item && clear tester minecraft:emerald 0",
                  "bot inventory-close", "bot quit", "stop"]
    lines.append(r"reject-log (?i)panicked|failed to register|failed.*recovery|\[bot\] error:")
    return "\n".join(lines) + "\n"


def main():
    from port_jar import safe_path, write_files

    parser = argparse.ArgumentParser(description="Read reviewed Curios grant calls and probe capacity on stand-ins.")
    parser.add_argument("jar", type=Path)
    parser.add_argument("--add-slots", required=True, metavar="OWNER.METHOD")
    parser.add_argument("--probe", nargs=2, metavar=("ITEM", "FILE"))
    parser.add_argument("--overflow", action="store_true")
    args = parser.parse_args()
    try:
        report = grants(args.jar, args.add_slots)
        if args.probe:
            key, output = args.probe
            path = safe_path(Path(output))
            if path.exists() or path.suffix != ".txt" or key not in report["grants"]:
                raise ValueError("probe needs a recognized grant and a new .txt file")
            write_files({path: grant_probe(report["grants"][key]["modifier"]["amount"], path, args.overflow).encode()})
        print(json.dumps(report, indent=2, sort_keys=True))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
