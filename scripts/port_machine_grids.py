"""Generate a native charged-grid gameplay check from a pinned release and local menu map.

Only the reviewed one-fuel, one-result job shape is supported. This is not
a vanilla recipe-registration probe. Unknown serializers are out of scope;
unrecognized details within the selected serializers abort the entire batch.
"""

import argparse
import hashlib
import re
import tomllib
import zipfile
from pathlib import Path
from typing import NamedTuple

from port_crafting import CraftMenu, crafting_grid, ingredient, item, simple_result
from port_jar import Release, canonical, identifier, reason, safe_path, write_files


class Case(NamedTuple):
    name: str
    grid: dict
    output: str
    count: int
    heat: int
    ticks: int
    fuel: str
    capacity: int
    reserve: int
    cost: int


def number(value, lo=1, hi=32767):
    if type(value) is not int or not lo <= value <= hi:
        raise ValueError(f"expected an integer in {lo}..{hi}")
    return value


def exact(value, keys):
    if not isinstance(value, dict) or value.keys() != keys:
        raise ValueError(f"expected exactly {sorted(keys)}")
    return value


def resource(release, path):
    if (not isinstance(path, str) or canonical(path) != path or path in release.issues
            or path not in release.data):
        raise ValueError(f"missing or ambiguous resource {path!r}")
    return release.data[path][0]


def validate(profile, release):
    exact(profile, {"name", "mod", "sha256", "station", "shaped", "single", "thermal",
                    "rows", "cells", "fuel", "output", "start", "tiers"})
    for key in ("name", "mod"):
        if (not isinstance(profile[key], str) or not re.fullmatch("[a-z][a-z0-9_-]{0,62}", profile[key])
                or not identifier(profile[key])):
            raise ValueError(f"invalid {key}")
    if release.sha256 != profile["sha256"]:
        raise ValueError("release SHA-256 mismatch")
    item(profile["station"])
    if item(profile["shaped"]) == item(profile["single"]):
        raise ValueError("ambiguous serializer")
    player = number(profile["rows"], 2, 6) * 9
    cells = profile["cells"]
    if not isinstance(cells, list) or len(cells) != 9:
        raise ValueError("expected a nine-cell layout")
    slots = [*cells, profile["output"], profile["fuel"], profile["start"]]
    if len({number(slot, 0, player - 1) for slot in slots}) != len(slots):
        raise ValueError("overlapping machine slots")
    return CraftMenu(player, tuple(cells), profile["output"], ())


def fuels(profile, release):
    """A single, explicitly selected member of each reviewed release fuel tier."""
    thermal = exact(resource(release, profile["thermal"]), {"level_1", "level_2", "level_3"})
    choices = profile["tiers"]
    if not isinstance(choices, dict) or not choices or not choices.keys() <= thermal.keys():
        raise ValueError("expected reviewed fuel tiers")
    result = {}
    members = set()
    minimum = 0
    for level in range(1, 4):
        name = f"level_{level}"
        entry = exact(thermal[name], {"charge_capacity", "processing_cost"})
        cost = number(entry["processing_cost"])
        capacity = number(entry["charge_capacity"], minimum + cost)
        if name in choices:
            pick = exact(choices[name], {"tag", "item"})
            ns, key = item(pick["tag"]).split(":")
            path = f"{ns}/tags/item/{key}.json"
            tag = resource(release, path)
            stack = item(pick["item"])
            if (reason(path, tag, set())
                    or not all(isinstance(v, str) and not v.startswith("#") for v in tag["values"])
                    or stack not in tag["values"] or members.intersection(tag["values"])):
                raise ValueError(f"unverified fuel at {name}")
            members.update(tag["values"])
            result[level] = stack, capacity, minimum, cost
        minimum = capacity
    return result


def signature(grid):
    """Reject potentially overlapping translations and mirrors, even across serializers."""
    top = min(slot // 3 for slot in grid)
    left = min(slot % 3 for slot in grid)
    right = max(slot % 3 for slot in grid)
    direct = sorted((slot // 3 - top, slot % 3 - left, stack) for slot, stack in grid.items())
    mirror = sorted((slot // 3 - top, right - slot % 3, stack) for slot, stack in grid.items())
    return tuple(min(direct, mirror))


def cases(profile, release):
    tiers = fuels(profile, release)
    rows = []
    seen = set()
    for path in sorted(release.data):
        if path.split("/")[1] != "recipe":
            continue
        data = resource(release, path)
        if not isinstance(data, dict) or not isinstance(data.get("type"), str):
            raise ValueError(f"{path}: unknown recipe serializer")
        kind = data["type"]
        if kind not in (profile["shaped"], profile["single"]):
            continue
        fields = {"type", "required_heat_level", "processing_time", "result"}
        if kind == profile["shaped"]:
            exact(data, fields | {"pattern", "key"})
            # Only reuse the grid decoder. Activation, fuel and output are
            # checked through this station's own menu, never a crafting table.
            cells = crafting_grid(dict(data, type="minecraft:crafting_shaped"))
        else:
            exact(data, fields | {"ingredient"})
            cells = {0: data["ingredient"]}
        grid = {}
        for index, value in cells.items():
            # Do not guess a witness from alternatives, tags or catalysts.
            exact(value, {"item"})
            grid[index] = ingredient(value, {})
        key = signature(grid)
        if key in seen:
            raise ValueError(f"{path}: duplicate machine input")
        seen.add(key)
        output, count = simple_result(data)
        heat = number(data["required_heat_level"], 1, 3)
        ticks = number(data["processing_time"], 100, 6000)
        if heat not in tiers:
            raise ValueError(f"{path}: missing reviewed fuel")
        rows.append(Case(path, grid, output, count, heat, ticks, *tiers[heat]))
    if not 1 <= len(rows) <= 16:
        raise ValueError("expected 1..16 machine jobs in one loaded chunk")
    return rows


def check(condition, timeout=10):
    return f"await-cmd {timeout} ^Test passed$ && execute {condition}"


def open_at(menu, pos, slot, stack, count=1):
    return [f"bot use {pos} north", f"bot expect inventory-within 10 slot {menu.player + 35} minecraft:barrier 1",
            f"bot expect inventory-within 10 slot {slot} {stack} {count}"]


def activate(profile, menu, case, pos, first):
    lines = [f"cmd setblock {pos} {profile['station']}[facing=north]",
             check(f"if block {pos} {profile['station']}"), "cmd clear maker"]
    for index, stack in case.grid.items():
        lines.append(f"cmd item replace entity maker inventory.{index} with {stack}")
    lines.extend([f"cmd item replace entity maker inventory.9 with {case.fuel}",
                  "cmd item replace entity maker hotbar.8 with minecraft:barrier",
                  check('if data entity maker Inventory[{Slot:8b,id:"minecraft:barrier"}]')])
    lines += open_at(menu, pos, menu.player + 9, case.fuel)
    for index, stack in case.grid.items():
        slot = menu.cells[index]
        lines.extend([f"bot inventory-click {menu.player + index} left",
                      f"bot inventory-click {slot} left", f"bot expect inventory-within 10 slot {slot} {stack} 1"])
    start = profile["start"]
    if first:
        lines.extend(["# No fuel: the job must not start or consume a single grid entry.",
                      f"bot inventory-click {start} left", rf"await 10 \[bot\] did: inventory-click {start} left"])
        for i, stack in case.grid.items():
            lines.append(rf'await-cmd 10 following block data: (?=.*count: 1\b)(?=.*id: "{re.escape(stack)}")'
                         f' && data get block {pos} input[{i}]')
        lines.append(check(f"unless data block {pos} job unless data block {pos} output.id"))
    job = (f'job{{cost:{case.cost},minimum_charge:{case.reserve},required_heat_level:{case.heat}L,'
           f'result:{{id:"{case.output}",count:{case.count}}},ticks:{case.ticks}}}')
    # Bot commands are asynchronous. Do not spend the server's charge deadline
    # while the client is still processing the earlier grid clicks.
    lines.extend([f"bot inventory-click {menu.player + 9} left", f"bot inventory-click {profile['fuel']} left",
                  rf"await 30 \[bot\] did: inventory-click {profile['fuel']} left",
                  f"await-cmd 10 following block data: {case.capacity}$ && data get block {pos} charge",
                  f"bot inventory-click {start} left", rf"await 10 \[bot\] did: inventory-click {start} left",
                  check(f"if data block {pos} {job} unless data block {pos} input[].id "
                        f"unless data block {pos} fuel.id unless data block {pos} output.id"),
                  "bot inventory-close", r"await 10 \[bot\] did: inventory-close",
                  check('if data entity maker Inventory[{Slot:8b,id:"minecraft:barrier",count:1}] '
                        'unless data entity maker Inventory[1]')])
    return lines


def collect(menu, case, pos, index):
    output = f'id:"{case.output}",count:{case.count}'
    lines = [check(f"if data block {pos} output{{{output}}} unless data block {pos} job", case.ticks // 10 + 30),
             f"await-cmd 10 following block data: {case.capacity - case.cost}$ && data get block {pos} charge"]
    lines += open_at(menu, pos, menu.result, case.output, case.count)
    lines.extend([f"bot inventory-click {menu.result} left", f"bot inventory-click {menu.player + index} left",
                  f"bot expect inventory-within 10 slot {menu.player + index} {case.output} {case.count}",
                  "bot inventory-close", r"await 10 \[bot\] did: inventory-close",
                  check(f"if data entity maker Inventory[{{Slot:{9 + index}b,{output}}}] "
                        f"unless data block {pos} output.id unless data block {pos} input[].id "
                        f"unless data block {pos} fuel.id unless data block {pos} job")])
    return lines


def render(profile, release):
    menu = validate(profile, release)
    batch = cases(profile, release)
    join = ["start", "botstart maker", r"await 30 \[bot\] joined as maker"]
    lines = [f"# Source SHA-256: {release.sha256}", f"mods target/mods/{profile['mod']}.mmc",
             *join, "cmd op maker", "cmd gamemode creative maker", "cmd gamerule minecraft:spawn_mobs false",
             "cmd forceload add 1024 1024 1039 1039",
             check("if loaded 1024 119 1024 if loaded 1039 119 1039", 60),
             # Terrain cleared to build the arena may shed leaf litter or other fixtures into the test inventory.
             "cmd gamerule minecraft:block_drops false",
             "cmd fill 1024 119 1024 1039 119 1039 minecraft:stone",
             "await 30 Successfully filled|No blocks were filled", "cmd fill 1024 120 1024 1039 129 1039 minecraft:air",
             "await 30 Successfully filled|No blocks were filled",
             "cmd kill @e[type=minecraft:item,x=1024,y=118,z=1024,dx=15,dy=16,dz=15]",
             check("unless entity @e[type=minecraft:item,x=1024,y=118,z=1024,dx=15,dy=16,dz=15]"),
             "cmd gamerule minecraft:block_drops true",
             "cmd tp maker 1025.5 120 1025.5 0 0", "cmd gamemode survival maker"]
    after = []
    final = []
    for index, case in enumerate(batch):
        x, z = 1025 + 4 * (index % 4), 1027 + 4 * (index // 4)
        pos = f"{x} 120 {z}"
        move = ["", f"# {case.name}", f"cmd tp maker {x}.5 120 {z - 2}.5 0 0"]
        lines += move + activate(profile, menu, case, pos, not index)
        after += move + collect(menu, case, pos, index)
        final.append(f'if data entity maker Inventory[{{Slot:{9 + index}b,id:"{case.output}",count:{case.count}}}]')
    lines += ["", "# Stop while the last job is active. Rejoin the same world and collect every result.",
              check(f"if data block {pos} job unless data block {pos} output.id"),
              r"reject-log (?i)panicked|failed to register|\[bot\] error", "bot quit", "stop", *join,
              check(f"if loaded {pos}", 60), *after,
              check(" ".join(final) + f" unless data entity maker Inventory[{len(batch) + 1}]"),
              r"reject-log (?i)panicked|failed to register|\[bot\] error", "bot quit", "stop"]
    return ("\n".join(lines) + "\n").encode()


def header(body):
    return b"# Generated by scripts/port_machine_grids.py " + hashlib.sha256(body).hexdigest().encode()


def generate(jar, fixture, out, write):
    profile = tomllib.loads(safe_path(fixture).read_text(encoding="utf-8-sig"))
    body = render(profile, Release(jar, normalize=False))
    path = safe_path(out / (profile["name"] + ".txt"))
    data = header(body) + b"\n" + body
    if path.exists():
        existing = path.read_bytes().replace(b"\r\n", b"\n")
        if existing == data:
            return False
        line, _, rest = existing.partition(b"\n")
        if write and line != header(rest):
            raise ValueError(f"{path}: refusing to overwrite a manual or edited scenario")
    if write:
        write_files({path: data})
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    try:
        changed = generate(args.jar, args.fixture, args.out, args.write)
        print(f"{int(changed)} scenario changes")
        return int(changed and not args.write)
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    raise SystemExit(main())
