"""Generate native transaction scenarios from one reviewed action and two outcomes."""

import argparse
import hashlib
import re
import tomllib
from pathlib import Path

from port_jar import safe_path, write_files

TRANSFER = ("host_before_transfer_commit", "host_after_transfer_commit", "host_before_transfer_retirement")
DROP = ("host_before_drop_entity_persist", "host_after_drop_entity_persist", "host_after_drop_retirement")


def cell_checks(rows):
    """Check every distinct world position in a placement or teardown decision."""
    if not isinstance(rows, list) or not 1 <= len(rows) <= 8:
        raise ValueError("expected one to eight cells")
    checks = {"before": [], "after": []}
    seen = set()
    selector = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+(?:\[[a-z0-9_]+=[a-z0-9_-]+(?:,[a-z0-9_]+=[a-z0-9_-]+)*\])?")
    for row in rows:
        if not isinstance(row, dict) or row.keys() != {"pos", "before", "after"}:
            raise ValueError("invalid cell")
        pos = row["pos"]
        if (not isinstance(pos, list) or len(pos) != 3
                or any(type(n) is not int or not -(2**31) <= n < 2**31 for n in pos)
                or tuple(pos) in seen):
            raise ValueError("invalid or duplicate cell position")
        seen.add(tuple(pos))
        for phase, steps in checks.items():
            state = row[phase]
            if not isinstance(state, str) or len(state) > 512 or not selector.fullmatch(state):
                raise ValueError(f"invalid {phase} block selector")
            steps.append(f"await-cmd 15 ^Test passed$ && execute if block {' '.join(map(str, pos))} {state}")
    if checks["before"] == checks["after"]:
        raise ValueError("expected a change to at least one cell")
    return {phase: "\n".join(steps) for phase, steps in checks.items()}


def player_item_checks(rows):
    """Check the player's total, plus an exact source slot when supplied."""
    if not isinstance(rows, list) or not 1 <= len(rows) <= 41:
        raise ValueError("expected one to 41 player items")
    result = {"before": [], "after": []}
    items, slots = set(), set()
    for row in rows:
        if not isinstance(row, dict) or row.keys() - {"slot", "marker"} != {"item", "before", "after"}:
            raise ValueError("expected a player item and two totals")
        item = row["item"]
        if (not isinstance(item, str) or len(item) > 256 or item == "minecraft:air"
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", item) or item in items):
            raise ValueError("invalid or duplicate player item")
        items.add(item)
        marker = row.get("marker")
        if "marker" in row and ("slot" not in row or type(marker) is not int
                                or not -(2**31) <= marker < 2**31 or row["before"] == row["after"] == 0):
            raise ValueError("expected a signed marker and a nonempty source or destination slot")
        if "slot" in row:
            slot = row["slot"]
            if (type(slot) is not int or not (0 <= slot < 36 or 100 <= slot <= 103 or slot == -106)
                    or slot in slots):
                raise ValueError("invalid or duplicate inventory slot")
            slots.add(slot)
        for phase, steps in result.items():
            count = row[phase]
            if type(count) is not int or not 0 <= count <= (99 if "slot" in row else 41 * 99):
                raise ValueError(f"invalid {phase} item count")
            match = f"Found {count} matching item" if count else "No items were found on player tester"
            steps.append(f"await-cmd 15 {match} && clear tester {item} 0")
            if "slot" in row:
                fields = f'Slot:{slot}b' + (f',id:"{item}",count:{count}' if count else "")
                if count and marker is not None:
                    fields += f',components:{{"minecraft:custom_data":{{Marker:{marker}}}}}'
                condition = "if" if count else "unless"
                steps.append(f"await-cmd 15 ^Test passed$ && execute {condition} data entity tester Inventory[{{{fields}}}]")
    return {phase: "\n".join(steps) for phase, steps in result.items()}


def balance_checks(rows):
    """Check conserved integer block fields, including stores captured inside a moving body."""
    if not isinstance(rows, list) or not 2 <= len(rows) <= 8:
        raise ValueError("expected two to eight balances")
    checks = {"before": [], "after": []}
    seen = set()
    deltas = []
    for row in rows:
        if not isinstance(row, dict) or row.keys() - {"pos", "path", "type", "before", "after"}:
            raise ValueError("invalid balance")
        pos, path, kind = row.get("pos"), row.get("path"), row.get("type", "int")
        if (not isinstance(pos, list) or len(pos) != 3
                or any(type(n) is not int or not -(2**31) <= n < 2**31 for n in pos)
                or not isinstance(path, str) or len(path) > 256
                or not re.fullmatch(r"\w+(?:\[\d*\])?(?:\.\w+(?:\[\d*\])?)*", path, re.ASCII)
                or kind not in ("int", "long")):
            raise ValueError("invalid balance location or numeric type")
        key = (tuple(pos), path)
        if key in seen:
            raise ValueError("duplicate balance")
        seen.add(key)
        suffix, limit = ("L", 2**63) if kind == "long" else ("", 2**31)
        coordinates = " ".join(map(str, pos))
        label = ", ".join(map(str, pos))
        for phase, steps in checks.items():
            value = row.get(phase)
            if type(value) is not int or not 0 <= value < limit:
                raise ValueError(f"invalid {phase} balance")
            steps.append(f"await-cmd 15 ^{label} has the following block data: {value}{suffix}$"
                         f" && data get block {coordinates} {path}")
        deltas.append(row["after"] - row["before"])
    if not any(deltas) or sum(deltas):
        raise ValueError("expected a nonzero, conserved transfer")
    return {phase: "\n".join(steps) for phase, steps in checks.items()}


def transfer_fixture(row, kind, *extra):
    if set(row) - {"name", "mods", "prepare", kind} or not isinstance(row.get("name"), str):
        raise ValueError(f"expected a {kind} fixture name, packages and optional placement steps")
    config = row[kind]
    if not isinstance(config, dict) or config.keys() != {"pos", "block", "item", "marker", *extra}:
        raise ValueError(f"invalid {kind} fixture fields")
    pos, block, item, marker = (config[k] for k in ("pos", "block", "item", "marker"))
    if (not isinstance(pos, list) or len(pos) != 3
            or any(type(n) is not int or not -(2**31) + 2 <= n <= 2**31 - 3 for n in pos)
            or type(marker) is not int or not -(2**31) <= marker < 2**31
            or not all(isinstance(v, str) and re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", v)
                       for v in (item, block))):
        raise ValueError(f"invalid {kind} position, block, item or marker")
    if "prepare" in row and (not isinstance(row["prepare"], str) or not row["prepare"].strip()):
        raise ValueError(f"missing {kind} placement steps")
    return pos, block, item, marker


def menu_session(x, y, z):
    site = f"{x} {y} {z}"
    load = (f"cmd forceload add {x} {z-2} {x} {z}\n"
            f"await-cmd 30 ^Test passed$ && execute if loaded {site} if loaded {x} {y} {z-2}")
    join = ("botstart tester\nawait 30 \\[bot\\] joined as tester\ncmd gamemode survival tester\n"
            f"cmd tp tester {x + 0.5} {y} {z - 1.5}\nawait 10 \\[bot\\] teleported to")
    return load, join


def installed_menu(config, site, path, check, view, exact):
    """Resolve a second managed menu and its inventory inside a single marked carrier."""
    c = config["installed"]
    if (not isinstance(c, dict) or set(c) != {"item", "marker", "slot", "path", "saved_slot", "open", "ready"}
            or not re.fullmatch(r"\w+", path, re.ASCII)
            or not isinstance(c["path"], str) or len(c["path"]) > 128
            or not re.fullmatch(r'(?:\w+|"[a-z0-9_.-]+:[a-z0-9_./-]+")(?:\.\w+)*', c["path"], re.ASCII)
            or any(type(c[k]) is not int or not 0 <= c[k] < 128 for k in ("slot", "saved_slot"))
            or type(c["marker"]) is not int or not -(2**31) <= c["marker"] < 2**31
            or c["marker"] == config["marker"] or c["item"] == config["item"]):
        raise ValueError("expected a separate marked carrier, byte slots and a relative inventory path")

    def item(value):
        if (not isinstance(value, str) or value == "minecraft:air" or len(value) > 256
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", value)):
            raise ValueError("invalid installed menu item")
        return value

    def button(pair, limit):
        if (not isinstance(pair, list) or len(pair) != 2
                or type(pair[0]) is not int or not 0 <= pair[0] < limit):
            raise ValueError("expected a managed slot and its icon")
        return f"bot expect inventory-within 8 slot {pair[0]} {item(pair[1])} 1"

    carrier = (f'{{Slot:{c["slot"]}b,id:"{item(c["item"])}",count:1,'
               f'components:{{"minecraft:custom_data":{{Marker:{c["marker"]}}}}}}}')
    install = f"cmd data merge block {site} {{{path}:[{carrier}]}}"
    check += (f"if data block {site} {path}[{carrier}] unless data block {site} {path}[1] "
              f'unless data entity tester Inventory[{{id:"{c["item"]}"}}] '
              f"positioned {site} unless entity @e[type=minecraft:item,distance=..4] ")
    nested = f'{path}[0].components."minecraft:custom_data".{c["path"]}'
    open_button = button(c["open"], 54)
    ready = button(c["ready"], config["hotbar"] - 27)
    if c["ready"][0] == config["slot"]:
        raise ValueError("the menu readiness icon cannot occupy the destination slot")
    view = f'{view}\n{open_button}\nbot inventory-click {c["open"][0]} left\n{ready}'
    return install, nested, check, view, f'Slot:{c["saved_slot"]}b,{exact}'


def menu_cases(row):
    """Shift one marked item between the player and an empty persisted slot list."""
    installed = isinstance(row["menu"], dict) and "installed" in row["menu"]
    extra = ("installed",) if installed else ()
    (x, y, z), block, item, marker = transfer_fixture(row, "menu", "slot", "hotbar", "path", *extra)
    slot, hotbar, path = (row["menu"][k] for k in ("slot", "hotbar", "path"))
    if (type(slot) is not int or type(hotbar) is not int or not 0 <= slot < hotbar - 27 <= 54
            or not isinstance(path, str) or len(path) > 256 or not re.fullmatch(r"\w+(?:\.\w+)*", path, re.ASCII)):
        raise ValueError("expected menu slot, first hotbar index and saved stack list path")
    site = f"{x} {y} {z}"
    load, join = menu_session(x, y, z)
    stack = f"{item}[minecraft:custom_data={{Marker:{marker}}}]"
    exact = f'id:"{item}",count:1,components:{{"minecraft:custom_data":{{Marker:{marker}}}}}'
    check = f"await-cmd 10 ^Test passed$ && execute if block {site} {block} "
    prepare = row.get("prepare", f"cmd setblock {site} {block}")
    view = f"bot hotbar 8\nbot use {site}"
    saved = exact
    if installed:
        command, path, check, view, saved = installed_menu(row["menu"], site, path, check, view, exact)
        prepare += "\n" + command
    player = (f"{check}unless data block {site} {path}[0] if data entity tester Inventory[{{{exact}}}]\n"
              f"await-cmd 10 Found 1 matching item && clear tester {item} 0")
    stored = (f"{check}if data block {site} {path}[{{{saved}}}] unless data block {site} {path}[1]\n"
              f"await-cmd 10 No items were found on player tester && clear tester {item} 0")
    setup = "\n".join([load, f"cmd fill {x} {y-1} {z-2} {x} {y-1} {z} minecraft:stone",
                       f"cmd fill {x} {y} {z-2} {x} {y+2} {z} minecraft:air",
                       prepare, join, f"cmd item replace entity tester hotbar.0 with {stack}", player])

    def move(index):
        return (f"{view}\nbot expect inventory-within 8 slot {index} {item} 1\n"
                f"bot inventory-click {index} shift-left")

    def observe(steps):
        return "\n".join([load, join, steps, "bot quit"])

    cases = {}
    for name, index, before, after in (("insert", hotbar, player, stored), ("take", slot, stored, player)):
        prepare = setup if name == "insert" else "\n".join([setup, move(hotbar), stored, "bot inventory-close"])
        cases.update(render(dict(name=f"{row['name']}-{name}", mods=row.get("mods"),
                                 prepare=prepare + "\nbot quit", trigger="\n".join([load, join, before, move(index)]),
                                 success=after + "\nbot quit", before=observe(before), after=observe(after))))
    return cases


def break_inventory_cases(row):
    """Destroy a machine and recover its block loot and each marked slot exactly once."""
    cfg = row["break_inventory"]
    if (set(row) != {"name", "mods", "prepare", "break_inventory"}
            or not isinstance(row["prepare"], str) or not row["prepare"].strip()
            or not isinstance(cfg, dict) or cfg.keys() != {"pos", "block", "drop", "contents"}
            or not isinstance(cfg["contents"], list) or not 1 <= len(cfg["contents"]) <= 8):
        raise ValueError("expected machine placement, block drop and one to eight inventories")
    cell = cell_checks([dict(pos=cfg["pos"], before=cfg["block"], after="minecraft:air")])
    x, y, z = cfg["pos"]
    if any(not -(2**31) + 4 <= n <= 2**31 - 5 for n in (x, y, z)):
        raise ValueError("invalid machine position")
    pos = f"{x} {y} {z}"
    load = (f"cmd forceload add {x-3} {z-3} {x+3} {z+3}\n"
            f"await-cmd 30 ^Test passed$ && execute if loaded {pos}")
    near = f"type=minecraft:item,x={x+0.5},y={y+0.5},z={z+0.5},distance=..3"

    def item_id(value):
        if (not isinstance(value, str) or len(value) > 256 or value == "minecraft:air"
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", value)):
            raise ValueError("invalid break drop")
        return value

    drops = [f'{{id:"{item_id(cfg["drop"])}",count:1}}']
    paths, markers = set(), set()
    ready = [cell["before"]]
    for stack in cfg["contents"]:
        if not isinstance(stack, dict) or stack.keys() != {"path", "item", "count", "marker"}:
            raise ValueError("expected a marked stack")
        path, count, marker = stack["path"], stack["count"], stack["marker"]
        if (not isinstance(path, str) or len(path) > 128 or not re.fullmatch(r"\w+(?:\.\w+)*", path, re.ASCII)
                or path in paths or type(count) is not int or not 1 <= count <= 99
                or type(marker) is not int or not -(2**31) <= marker < 2**31 or marker in markers):
            raise ValueError("expected distinct inventory paths, markers and valid counts")
        paths.add(path)
        markers.add(marker)
        item = item_id(stack["item"])
        if item == cfg["drop"] and count == 1:
            raise ValueError("marked item also matches unmarked block loot")
        nbt = (f'{{id:"{item}",count:{count},components:'
               f'{{"minecraft:custom_data":{{Marker:{marker}}}}}}}')
        ready.append(f"await-cmd 15 ^Test passed$ && execute if data block {pos} {path}[{nbt}]"
                     f" unless data block {pos} {path}[1]")
        drops.append(nbt)
    ready.append(f"await-cmd 15 ^Test passed$ && execute unless entity @e[{near}]")
    before = "\n".join(ready)
    # Check identities as well as the total: a duplicate cannot mask a missing
    # input, even if the two source items share an ID.
    one = r"await-cmd 20 ^Test passed\. Count: 1$ && execute if entity "
    after = "\n".join([cell["after"], *(f"{one}@e[{near},nbt={{Item:{drop}}}]" for drop in drops),
                       rf"await-cmd 20 ^Test passed\. Count: {len(drops)}$ && execute if entity @e[{near}]"])
    return render(dict(name=row["name"], mods=row["mods"], drop=True,
                       prepare=f"{load}\n{row['prepare'].strip()}\n{before}",
                       trigger=f"{load}\n{before}\ncmd setblock {pos} minecraft:air destroy",
                       success=after, before=f"{load}\n{before}", after=f"{load}\n{after}"))


def result_cases(row):
    """Shift a result to an empty saved list while a full inventory forces a world output."""
    fields = {"name", "mods", "prepare", "open", "result"}
    if (set(row) != fields or not isinstance(row["result"], dict)
            or any(not isinstance(row[k], str) or not row[k].strip() for k in ("prepare", "open"))):
        raise ValueError("expected placement, menu opening and a result fixture")
    spec = row["result"]
    if spec.keys() != {"pos", "path", "slot", "ready", "settled", "product", "overflow"}:
        raise ValueError("invalid result fixture fields")
    pos, path, slot = spec["pos"], spec["path"], spec["slot"]
    if (not isinstance(pos, list) or len(pos) != 3
            or any(type(v) is not int or not -(2**31) + 4 <= v <= 2**31 - 4 for v in pos)
            or type(slot) is not int or not 0 <= slot < 54
            or not isinstance(path, str) or len(path) > 256 or not re.fullmatch(r"\w+(?:\.\w+)*", path, re.ASCII)):
        raise ValueError("expected result position, slot and saved stack list path")

    def stack(value, allow_empty=False):
        if (not isinstance(value, list) or len(value) != 2 or not isinstance(value[0], str)
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", value[0])
                or type(value[1]) is not int or not 0 <= value[1] <= 99
                or (value[0] == "minecraft:air") != (value[1] == 0)
                or (not allow_empty and not value[1])):
            raise ValueError("expected result item and count")
        return value

    def menu(rows):
        checks = {}
        if not isinstance(rows, list):
            raise ValueError("expected result menu observations")
        for entry in rows:
            if (not isinstance(entry, list) or len(entry) != 3 or type(entry[0]) is not int
                    or not 0 <= entry[0] < 54 or entry[0] in checks):
                raise ValueError("expected distinct result menu slots")
            checks[entry[0]] = stack(entry[1:], True)
        return checks

    ready, settled = menu(spec["ready"]), menu(spec["settled"])
    if (slot not in ready or not ready[slot][1] or ready.keys() != settled.keys()
            or not any(ready[i] != settled[i] for i in ready if i != slot)):
        raise ValueError("expected preview and changed input on matching menu slots")
    product, count = stack(spec["product"])
    drop, amount = stack(spec["overflow"])
    if ready[slot][0] != product or count % ready[slot][1]:
        raise ValueError("expected whole preview batches in destination")
    x, y, z = pos
    site = f"{x} {y} {z}"
    load, join = menu_session(x, y, z)
    full = "await-cmd 10 ^Found 2304 matching item && clear tester minecraft:cobblestone 0"
    setup = "\n".join([load, "cmd difficulty peaceful",
                       f"cmd fill {x-3} {y-1} {z-4} {x+3} {y-1} {z+3} minecraft:stone",
                       f"cmd fill {x-3} {y} {z-4} {x+3} {y+3} {z+3} minecraft:air",
                       join, row["prepare"].strip(), "cmd give tester minecraft:cobblestone 2304", full, "bot quit"])
    nearby = f"type=minecraft:item,x={x},y={y},z={z},distance=..6"
    one = r"await-cmd 20 ^Test passed\. Count: 1$ && execute if entity "
    empty = (f"await-cmd 15 ^Test passed$ && execute unless data block {site} {path}[0] "
             f"unless entity @e[{nearby}]")
    paid = (f'await-cmd 15 ^Test passed$ && execute if data block {site} {path}[{{id:"{product}",count:{count}}}] '
            f'unless data block {site} {path}[1]\n'
            f'{one}@e[{nearby},nbt={{Item:{{id:"{drop}",count:{amount}}}}}]\n{one}@e[{nearby}]')

    def observe(checks):
        steps = [f"bot expect inventory-within 10 slot {i} {item} {n}" for i, (item, n) in checks.items()]
        # World queries can finish before the bot has even opened the screen.
        last = next(reversed(checks))
        item, n = checks[last]
        steps.append(f"await 15 did: expect inventory-within 10 slot {last} {re.escape(item)} {n}$")
        return "\n".join(steps)

    view = "\n".join([load, join, full, row["open"].strip()])
    before = "\n".join([view, observe(ready), empty])
    after = "\n".join([observe(settled), paid, full])
    close = "bot inventory-close\nbot quit"
    return render(dict(name=row["name"], mods=row["mods"], prepare=setup, drop=True,
                       trigger=f"{before}\nbot inventory-click {slot} shift-left",
                       success=f"{after}\n{close}", before=f"{before}\n{close}", after=f"{view}\n{after}\n{close}"))


def delivery_cases(row):
    """Repeat a player-triggered transfer with room for its payout and with all slots full."""
    delivery = row.get("delivery")
    if not isinstance(delivery, dict):
        raise ValueError("expected a delivery table")
    unchanged = "unchanged_block" in delivery
    fields = {"name", "mods", "prepare", "trigger", "delivery"}
    if not unchanged:
        fields.update(("before", "after"))
    if (set(row) != fields or not isinstance(row["name"], str)
            or any(not isinstance(row[k], str) or not row[k].strip()
                   for k in fields - {"name", "mods", "delivery"})
            or delivery.keys() - {"held", "modes", "offhand", "held_limit", "unchanged_block"}
            != {"pos", "item", "count"}):
        raise ValueError("expected delivery setup, trigger, source observations and payout")
    pos, item, count = (delivery[k] for k in ("pos", "item", "count"))
    if (not isinstance(pos, list) or len(pos) != 3
            or any(type(n) is not int or not -(2**31) <= n < 2**31 for n in pos)
            or not isinstance(item, str) or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", item)
            or item in ("minecraft:cobblestone", "minecraft:air")
            or type(count) is not int or not 1 <= count <= 99):
        raise ValueError("invalid delivery position, item or count")
    x, y, z = pos
    if unchanged:
        # No world debit: the exact hand and payout are the two owners.
        block = delivery["unchanged_block"]
        if ("held" not in delivery or not isinstance(block, str)
                or block in ("minecraft:air", "minecraft:cave_air", "minecraft:void_air")
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", block)):
            raise ValueError("an unchanged block requires a block id and a held debit")
        before = after = f"await-cmd 10 ^Test passed$ && execute if block {x} {y} {z} {block}"
    else:
        before, after = (row[k].strip() for k in ("before", "after"))
        if before == after or not all(re.search(r"^await-cmd ", s, re.M) for s in (before, after)):
            raise ValueError("expected distinct source observations")
    join = (f"await-cmd 30 ^Test passed$ && execute if loaded {x} {y} {z}\n"
            "botstart tester\nawait 30 \\[bot\\] joined as tester")
    capacity_count = 36 * 64
    prepare = row["prepare"].strip()
    modes = row["delivery"].get("modes", ["inventory", "overflow"])
    if (not isinstance(modes, list) or not modes
            or not all(mode in ("hand", "inventory", "merge", "overflow") for mode in modes)
            or len(modes) != len(set(modes)) or "hand" in modes and "held" not in row["delivery"]
            or "merge" in modes and count == 99):
        raise ValueError("invalid delivery modes")
    offhand = row["delivery"].get("offhand", False)
    if type(offhand) is not bool or "offhand" in row["delivery"] and "held" not in row["delivery"]:
        raise ValueError("delivery offhand requires a held input and a boolean flag")
    limit = row["delivery"].get("held_limit")
    if "held_limit" in row["delivery"] and (
            type(limit) is not int or not 2 <= limit <= 99 or "held" not in row["delivery"] or modes == ["hand"]):
        raise ValueError("expected a stackable held input, a limit of 2..99 and a multi-item case")
    hand, index = ("weapon.offhand", -106) if offhand else ("hotbar.0", 0)
    held = None
    if "held" in row["delivery"]:
        held = row["delivery"]["held"]
        if (not isinstance(held, str) or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", held)
                or held in (item, "minecraft:cobblestone", "minecraft:air")):
            raise ValueError("invalid delivery hand input")
        if not offhand:
            capacity_count -= 64
            join += "\nbot hotbar 0"

    def slot(index, key, n, stack_limit=None):
        patch = f',components:{{"minecraft:max_stack_size":{stack_limit}}}' if stack_limit else ""
        return (f'await-cmd 10 ^Test passed$ && execute if data entity tester '
                f'Inventory[{{Slot:{index}b,id:"{key}",count:{n}{patch}}}]'
                f'\nawait-cmd 10 ^Found {n} matching item && clear tester {key} 0')

    full = f"await-cmd 10 ^Found {capacity_count} matching item && clear tester minecraft:cobblestone 0"
    empty = f"await-cmd 10 No items were found on player tester && clear tester {item} 0"
    received = f"await-cmd 10 ^Found {count} matching item && clear tester {item} 0"
    near = f"type=minecraft:item,x={x},y={y},z={z},distance=..6"
    none = f"await-cmd 10 ^Test passed$ && execute unless entity @e[{near}]"
    one = r"await-cmd 20 ^Test passed\. Count: 1$ && execute if entity "
    dropped = f'{one}@e[{near},nbt={{Item:{{id:"{item}",count:{count}}}}}]\n{one}@e[{near}]'
    cases = {}
    for mode in modes:
        overflow = mode == "overflow"
        setup = prepare
        capacity = ""
        initial, final = before, after
        prior, credit = empty, received
        if held:
            n = 1 if mode == "hand" else 2
            # Leave the ordinary one-item replacement unmodified. A multi-input
            # case must retain the custom limit on the unconsumed item too.
            stack_limit = limit if n > 1 else None
            patch = f"[minecraft:max_stack_size={stack_limit}]" if stack_limit else ""
            setup += f"\ncmd item replace entity tester {hand} with {held}{patch} {n}"
            initial += "\n" + slot(index, held, n, stack_limit)
            if mode == "hand":
                final += f"\nawait-cmd 10 No items were found on player tester && clear tester {held} 0"
                credit = slot(index, item, count)
            else:
                final += "\n" + slot(index, held, 1, stack_limit)
        if mode == "merge":
            # Leave earlier slots empty so a second stack cannot pass the check.
            setup += f"\ncmd item replace entity tester hotbar.8 with {item} 1"
            prior, credit = slot(8, item, 1), slot(8, item, count + 1)
        if overflow:
            setup += f"\ncmd give tester minecraft:cobblestone {capacity_count}"
            capacity = "\n" + full
        ready = f"{initial}\n{prior}\n{none}{capacity}"
        payout = f"{empty}\n{dropped}" if overflow else f"{credit}\n{none}"
        done = f"{final}\n{payout}{capacity}\nbot quit"
        outcomes = render(dict(name=f"{row['name']}-{mode}", mods=row["mods"], drop=overflow,
                               prepare=f"{setup}\n{ready}\nbot quit",
                               trigger=f"{join}\n{ready}\n{row['trigger'].strip()}",
                               success=done, before=f"{join}\n{ready}\nbot quit", after=f"{join}\n{done}"))
        # A player-only exchange has no cross-owner transfer hook to interrupt.
        # Overflow is different: ground publication and the debit share a journal.
        if unchanged and not overflow:
            outcomes = {path: body for path, body in outcomes.items() if path.endswith("-normal.txt")}
        cases.update(outcomes)
    return cases


def portable_cases(row):
    """Exercise a portable menu against a saved block inventory, with either transfer direction."""
    pos, block, item, marker = transfer_fixture(row, "portable", "carrier", "menu", "slot", "count",
                                                "push", "pull", "action")
    c = row["portable"]
    carrier, menu, slot, count = (c[k] for k in ("carrier", "menu", "slot", "count"))
    if (type(menu) is not int or type(slot) is not int or not 0 <= slot < menu - 36 <= 54
            or type(count) is not int or not 1 <= count <= 99
            or not all(isinstance(v, str) and re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", v)
                       for v in (carrier, c["push"], c["pull"], c["action"]))
            or item in (carrier, "minecraft:air") or not row.get("prepare")):
        raise ValueError("expected portable carrier, menu, transfer upgrades, action and setup")
    x, y, z = pos
    site = f"{x} {y} {z}"
    load, join = menu_session(x, y, z)
    start = f"{load}\n{join}"
    stack = f"{item}[minecraft:custom_data={{Marker:{marker}}}]"
    match = (f'Slot:0b,id:"{item}",count:{count},components:'
             f'{{"minecraft:custom_data":{{Marker:{marker}}}}}')
    guards = player_item_checks([dict(item=carrier, slot=0, before=1, after=1),
                                 dict(item=item, before=0, after=0)])["before"]
    open_menu = f"bot hotbar 0\nbot use-item main\nbot expect inventory-within 10 menu {menu}"
    close = "bot inventory-close\nawait 10 did: inventory-close"

    def state(stored, inspect):
        location = (f"if data block {site} Items[{{{match}}}] unless data block {site} Items[1]"
                    if stored else f"unless data block {site} Items[0]")
        check = (f"await-cmd 15 ^Test passed$ && execute if block {site} {block} {location} "
                 f"unless entity @e[type=minecraft:item,x={x},y={y},z={z},distance=..5,nbt={{Item:{{id:\"{item}\"}}}}]")
        if not inspect:
            return f"{check}\n{guards}"
        expected = "minecraft:air 0" if stored else f"{item} {count}"
        return (f"{check}\n{guards}\n{open_menu}\nbot expect inventory-within 10 slot {slot} {expected}\n"
                f"await 12 did: expect inventory-within 10 slot {slot} {re.escape(expected)}$\n{close}\nbot quit")

    result = {}
    for direction in ("push", "pull"):
        pull = direction == "pull"
        setup = [load, f"cmd fill {x} {y-1} {z-2} {x} {y-1} {z} minecraft:stone",
                 f"cmd fill {x} {y} {z-2} {x} {y+2} {z} minecraft:air",
                 f"cmd setblock {site} {block}", join,
                 f"cmd item replace entity tester hotbar.0 with {carrier}",
                 f"cmd item replace entity tester hotbar.1 with {c[direction]}"]
        if pull:
            setup.append(f"cmd data merge block {site} {{Items:[{{{match}}}]}}")
        else:
            setup.append(f"cmd item replace entity tester hotbar.2 with {stack} {count}")
        setup.extend([f'await-cmd 10 ^Test passed$ && execute if data entity tester Inventory[{{Slot:1b,id:"{c[direction]}"}}]',
                      open_menu])
        if not pull:
            setup.extend([f"bot inventory-click {menu-7} shift-left",
                          f"bot expect inventory-within 10 slot {slot} {item} {count}"])
        setup.extend([row["prepare"].strip(), close, state(pull, False), "bot quit"])
        # The crash hook must be armed only for the interaction. Do not open a menu first.
        trigger = (f"{start}\n{state(pull, False)}\ncmd tp tester {x + 0.5} {y} {z - 1.5} 0 30\n"
                   r"await 10 \[bot\] teleported to" "\nbot hotbar 8\n"
                   "await-cmd 8 ^Test passed$ && execute if data entity tester {SelectedItemSlot:8}\n"
                   f"bot action {c['action']} pressed")
        result.update(render(dict(name=f"{row['name']}-{direction}", mods=row.get("mods"),
                                  prepare="\n".join(setup), trigger=trigger, success=state(not pull, True),
                                  before=f"{start}\n{state(pull, True)}",
                                  after=f"{start}\n{state(not pull, True)}")))
    return result


def fluid_cell_cases(row):
    """Probe one container of fluid stored in an opaque archive after a cell transfer."""
    if (set(row) != {"name", "mods", "prepare", "trigger", "open", "fluid_cell"}
            or not all(isinstance(row[k], str) and row[k].strip() for k in ("prepare", "trigger", "open"))):
        raise ValueError("expected a fluid cell fixture with setup, trigger and menu steps")
    cfg = row["fluid_cell"]
    slots = ("first_slot", "second_slot", "payout_slot", "gauge_slot")
    if (not isinstance(cfg, dict) or set(cfg) != {"cell", "empty", "filled", *slots}
            or not all(type(cfg[k]) is int and 0 <= cfg[k] <= 127 for k in slots)
            or len({cfg[k] for k in slots}) != len(slots)):
        raise ValueError("expected distinct fluid cell container, payout and gauge slots")
    cell = cell_checks([cfg["cell"]])
    empty, filled = cfg["empty"], cfg["filled"]
    items = player_item_checks([dict(item=empty, before=2, after=1),
                                dict(item=filled, before=0, after=1)])
    x, y, z = cfg["cell"]["pos"]
    load = (f"cmd forceload add {x} {z}\n"
            f"await-cmd 30 ^Test passed$ && execute if loaded {x} {y} {z}")
    join = "botstart tester\nawait 30 \\[bot\\] joined as tester"
    first, second, payout, gauge = (cfg[k] for k in slots)

    def attempt(slot):
        return (f"bot expect inventory-within 10 slot {slot} {empty} 1\n"
                f"bot inventory-click {slot} left\n"
                f"bot expect inventory-within 10 cursor {empty} 1\n"
                f"bot inventory-click {gauge} left")

    # A withdrawal consumes the very evidence being checked. Probe it once on
    # the first recovery boot, then only count the saved containers on restart.
    probe = (f"{items['before']}\n{row['open'].strip()}\n{attempt(first)}\n"
             f"bot expect inventory-within 10 slot {payout} {filled} 1\n"
             f"{attempt(second)}\nwait 1\nbot inventory-click {second} left\n"
             f"bot expect inventory-within 10 slot {second} {empty} 1\n"
             f"bot inventory-close\nawait 10 did: inventory-close\n"
             f"{cell['after']}\n{items['after']}\nbot quit")
    before = f"{load}\n{cell['before']}"
    after = f"{load}\n{cell['after']}"
    trigger = row["trigger"].strip()
    # Observe the donor before the carrier rejoins: an automatic pump may retry
    # on the first player tick, masking a torn pre-commit decision.
    return render(dict(name=row["name"], mods=row["mods"],
                       prepare=f"{load}\n{join}\n{row['prepare'].strip()}\n{cell['before']}\n{items['before']}\nbot quit",
                       trigger=f"{before}\n{join}\n{items['before']}\n{trigger}",
                       success=f"{cell['after']}\nbot quit",
                       before=f"{before}\ncmd tick unfreeze\n{join}\n{trigger}\n{cell['after']}\n{probe}",
                       after=f"{after}\ncmd tick unfreeze\n{join}\n{probe}"),
                  settled=f"{after}\n{join}\n{items['after']}\nbot quit")


def hopper_cases(row):
    """Use a pair of powered hoppers to observe a placed inventory without knowing its save format."""
    sided = isinstance(row.get("hopper"), dict) and "sides" in row["hopper"]
    extra = ("sides",) if sided else ()
    pos, block, item, marker = transfer_fixture(row, "hopper", *extra)
    banks = None
    if sided:
        from port_sided_checks import SidedBanks
        banks = SidedBanks.parse(pos, block, item, marker, row["hopper"]["sides"])
    x, y, z = pos
    carrier = f"{x} {y} {z}"
    top, bottom = f"{x} {y+1} {z}", f"{x} {y-1} {z}"
    push, pull = f"{x+1} {y+1} {z}", f"{x+1} {y-1} {z}"
    load = (f"cmd forceload add {x} {z} {x+1} {z}\n"
            f"await-cmd 30 ^Test passed$ && execute if loaded {carrier} if loaded {push}")
    place = row.get("prepare", f"cmd setblock {carrier} {block}")
    stack = f"{item}[minecraft:custom_data={{Marker:{marker}}}]"

    def inventory(at, count):
        if not count:
            return f"unless data block {at} Items[0]"
        match = (f'Slot:0b,id:"{item}",count:{count},components:'
                 f'{{"minecraft:custom_data":{{Marker:{marker}}}}}')
        return f"if data block {at} Items[{{{match}}}] unless data block {at} Items[1]"

    def check(source, destination):
        direct = ""
        if banks:
            direct = " " + banks.inspect((source, destination) == (0, 2), False)
            direct += f" unless entity @e[type=minecraft:item,x={x},y={y},z={z},distance=..6]"
        return (f"await-cmd 12 ^Test passed$ && execute if block {carrier} {block} "
                f"if block {top} minecraft:hopper if block {bottom} minecraft:hopper "
                f"{inventory(top, source)} {inventory(bottom, destination)}{direct}")

    # Start with two marked items below so extraction has to merge a nonempty slot.
    ready, inside, drained = check(1, 2), check(0, 2), check(0, 3)
    setup = "\n".join([load, f"cmd setblock {x} {y-2} {z} minecraft:stone",
                       f"cmd setblock {carrier} minecraft:air",
                       f"cmd setblock {pull} minecraft:redstone_block",
                       f"cmd setblock {bottom} minecraft:hopper[facing=down,enabled=false]", place,
                       f"cmd setblock {push} minecraft:redstone_block",
                       f"cmd setblock {top} minecraft:hopper[facing=down,enabled=false]",
                       f"cmd item replace block {top} container.0 with {stack} 1",
                       f"cmd item replace block {bottom} container.0 with {stack} 2", ready])
    unlock = f"cmd setblock {push} minecraft:air"
    drain = f"cmd setblock {pull} minecraft:air"

    def recover(expected):
        # Inspect the exact decision before a retry. Then drain the opaque inventory
        # and allow enough ticks for a duplicated item to reach the lower hopper.
        return "\n".join([load, expected, unlock, drain,
                          "cmd tick unfreeze", drained, "wait 1", drained])

    cases = {}
    for name, prepare, trigger, before, after in (
            ("push", setup, unlock, ready, inside),
            ("pull", "\n".join([setup, unlock, inside]), drain, inside, drained)):
        cases.update(render(dict(name=f"{row['name']}-{name}", mods=row.get("mods"), prepare=prepare,
                                 trigger="\n".join([load, before, trigger]), success=after,
                                 before=recover(before), after=recover(after)),
                            settled="\n".join([load, "wait 1", drained])))
    if banks:
        cases.update(banks.cases(row, render))
    return cases


def package_line(row):
    if (not isinstance(row.get("name"), str) or not re.fullmatch("[a-z][a-z0-9_-]{0,95}", row["name"])
            or not isinstance(row.get("mods"), list) or not row["mods"]
            or not all(isinstance(p, str) and re.fullmatch("[a-z][a-z0-9_-]{0,62}", p) for p in row["mods"])):
        raise ValueError("expected a case name and native packages")
    return "mods " + " ".join(f"target/mods/{mod}.mmc" for mod in row["mods"])


def fixture_steps(field, source):
    if re.search(r"^\s*(?:mods|config-file|start|stop|crash|recover-crash|start-crash|await-crash|expect-crash)\b",
                 source, re.I | re.M):
        raise ValueError(f"{field}: boot and injection steps belong to the generator")
    return source.strip()


def datapack_steps(pack):
    if not isinstance(pack, str) or not re.fullmatch(r"[a-z][a-z0-9_-]{0,63}", pack):
        raise ValueError("expected a single local datapack fixture name")
    return f"datapack tests/fixtures/{pack} {pack}", [
        f'cmd datapack enable "file/{pack}" last',
        f"await 30 Loaded datapack '{pack}'|already enabled",
    ]


def checkpoint_case(row, load, ready, frozen, resumed, settled, reloaded):
    """For in-place recipes, kill after a saved partial result, not at an invented transfer hook."""
    checkpoint = row["machine"]["checkpoint"]
    ticks = checkpoint.get("ticks")
    if not isinstance(ticks, list) or len(ticks) != 2 or not all(type(n) is int and 1 <= n <= 1000 for n in ticks):
        raise ValueError("expected two positive checkpoint tick budgets")
    steps = [package_line(row)]
    enable = []
    if "datapack" in checkpoint:
        stage, enable = datapack_steps(checkpoint["datapack"])
        steps.append(stage)
    if "config" in checkpoint:
        pair = checkpoint["config"]
        if (not isinstance(pair, list) or len(pair) != 2 or not all(
                isinstance(path, str) and re.fullmatch(r"[a-z0-9_-]+(?:/[a-z0-9_-]+)*\.json", path) for path in pair)):
            raise ValueError("expected a fixture and config JSON path")
        steps.append(f"config-file ../fixtures/{pair[0]} {pair[1]}")
    steps += [
        "start frozen", *enable, fixture_steps("prepare", row["prepare"]), load, ready,
        f"cmd tick step {ticks[0]}", frozen, "cmd tick freeze", "cmd save-all flush", "await 30 Saved the game",
        "crash", "", "start frozen", load, resumed, f"cmd tick step {ticks[1]}", settled, "cmd tick unfreeze",
        "stop", "", "start", load, reloaded, "stop",
        r"reject-log (?i)panicked|failed to commit|failed.*recovery|failed to register|That position is not loaded",
    ]
    return {f"{row['name']}-checkpoint.txt": encode_steps(steps)}


def machine_cases(row):
    """Observe an armed automatic recipe before a retry and after one complete operation."""
    machine = row["machine"]
    if isinstance(machine, dict) and "catalyst" in machine:
        from port_catalyst_checks import catalyst_case
        return catalyst_case(row, package_line, fixture_steps, datapack_steps, encode_steps)
    if isinstance(machine, dict) and "fluid_recipe" in machine:
        from port_fluid_machine_checks import block_recipe_checkpoint
        return block_recipe_checkpoint(row, checkpoint_case)
    if (row.keys() != {"name", "mods", "prepare", "machine"}
            or not isinstance(row["prepare"], str) or not row["prepare"].strip()
            or not isinstance(machine, dict)
            or machine.keys() - {"inputs", "catalysts", "outputs", "drop", "guard", "transfers", "exact_slots", "checkpoint"}
            or type(machine.get("exact_slots", False)) is not bool
            or not isinstance(machine.get("transfers", []), list)
            or not (machine.get("transfers") or
                    (machine.get("inputs") and (machine.get("outputs") or "drop" in machine)))):
        raise ValueError("expected machine inputs, products and setup")

    def block_guard(value):
        if not isinstance(value, str) or (value and not re.fullmatch(r"(?:if|unless) data block [^\r\n]+", value)):
            raise ValueError("expected a block guard")
        return value

    guard = block_guard(machine.get("guard", ""))

    def stack(entry, role):
        if not isinstance(entry, dict):
            raise ValueError("expected a machine stack")
        quantity = "amount" if "amount" in entry and role != "drop" else "count"
        fields = {"pos", "id", quantity, "components"}
        if role != "drop":
            fields.update(("path", "slot"))
        if "slot" in entry and (type(entry["slot"]) is not int or not 0 <= entry["slot"] <= 127
                                or "remainder_path" in entry or quantity != "count"):
            raise ValueError("expected a byte slot in an item list")
        if role == "inputs":
            fields.update(("consume", "remainder_path"))
        pos, item, n = (entry.get(k) for k in ("pos", "id", quantity))
        consume, components = entry.get("consume", n), entry.get("components")
        if (entry.keys() - fields or not isinstance(pos, list) or len(pos) != 3
                or any(type(v) is not int or not -(2**31) <= v < 2**31 for v in pos)
                or not isinstance(item, str) or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", item)
                or item == "minecraft:air" or type(n) is not int
                or not 1 <= n <= (99 if quantity == "count" else 2**31 - 1)
                or type(consume) is not int or not 1 <= consume <= n
                or ("components" in entry and (not isinstance(components, str)
                                              or not re.fullmatch(r"\{[^\r\n]+\}", components)))):
            raise ValueError("invalid machine stack or consumption")
        suffix = f",components:{components}" if components else ""

        def match(size):
            return f'{{id:"{item}",{quantity}:{size}{suffix}}}' if size else ""

        return tuple(pos), match(n), match(n - consume)

    def location(pos, path, slot=None):
        # Component-owned inventories use quoted resource IDs as compound keys.
        key = r'(?:\w+|"[a-z0-9_.-]+:[a-z0-9_./-]+")(?:\[(?:0|[1-9]\d*)\])?'
        if not isinstance(path, str) or not re.fullmatch(rf"{key}(?:\.{key})*", path, re.ASCII):
            raise ValueError("invalid machine stack path")
        site = loaded.setdefault(pos, " ".join(map(str, pos)))
        if slot is not None and path.endswith("]"):
            raise ValueError("expected a list path without a trailing index")
        return f"block {site} {path}", slot

    before, after, loaded, partial = {}, {}, {}, {}
    for role in ("inputs", "catalysts", "outputs"):
        entries = machine.get(role, [])
        if not isinstance(entries, list):
            raise ValueError("expected a list of machine stacks")
        for entry in entries:
            pos, full, left = stack(entry, role)
            key = location(pos, entry.get("path"), entry.get("slot"))
            # An output may reuse an input location once the remainder has moved.
            if (key in before and role != "outputs") or key in after:
                raise ValueError("overlapping machine stacks")
            if role != "outputs":
                before[key] = full
            if role == "catalysts":
                partial[key] = full
            if "remainder_path" in entry:
                # A belt inserts the leading product ahead of the reserved remainder.
                key = location(pos, entry["remainder_path"])
                if not left or key in before or key in after:
                    raise ValueError("expected a distinct destination for a partial input")
            if role != "inputs" or left:
                after[key] = left if role == "inputs" else full
    # A transfer keeps its identity and components. Derive both sides from a
    # single debit so a fixture cannot silently bless a loss or duplication.
    for transfer in machine.get("transfers", []):
        if not isinstance(transfer, dict) or "remainder_path" in transfer:
            raise ValueError("expected a machine transfer")
        source = transfer.copy()
        destination = source.pop("to", None)
        if (not isinstance(destination, dict) or not {"pos", "path"} <= destination.keys()
                or destination.keys() - {"pos", "path", "slot", "existing"}):
            raise ValueError("expected a transfer destination")
        existing = destination.get("existing", 0)
        if type(existing) is not int or existing < 0:
            raise ValueError("invalid destination balance")
        pos, full, left = stack(source, "inputs")
        debit = location(pos, source.get("path"), source.get("slot"))
        quantity = "amount" if "amount" in source else "count"
        target = {k: v for k, v in source.items() if k not in ("pos", "path", "slot")}
        target.update({k: v for k, v in destination.items() if k != "existing"})
        target[quantity] = existing + target.pop("consume", source[quantity])
        pos, merged, _ = stack(target, "outputs")
        credit = location(pos, target["path"], target.get("slot"))
        if debit == credit or any(key in before or key in after for key in (debit, credit)):
            raise ValueError("overlapping machine transfer")
        before[debit] = full
        if left:
            after[debit] = left
        if existing:
            before[credit] = stack(target | {quantity: existing}, "outputs")[1]
        after[credit] = merged
    if before == after:
        raise ValueError("machine decision must be observable")
    settled_guard = ""
    if "checkpoint" in machine:
        spec = machine["checkpoint"]
        if ("drop" in machine or not machine.get("exact_slots") or not isinstance(spec, dict)
                or spec.keys() - {"ticks", "intermediate", "config", "settled_guard", "datapack"}
                or not isinstance(spec.get("intermediate"), list) or not spec["intermediate"]):
            raise ValueError("expected a saved checkpoint of exact machine slots without drops")
        settled_guard = block_guard(spec.get("settled_guard", ""))
        for entry in spec["intermediate"]:
            pos, full, _ = stack(entry, "intermediate")
            key = location(pos, entry.get("path"), entry.get("slot"))
            if key in partial:
                raise ValueError("overlapping checkpoint slots or catalysts")
            partial[key] = full
        if partial in (before, after):
            raise ValueError("checkpoint must distinguish pending and completed work")
    ground = "drop" in machine
    pos = next(iter(loaded))
    if ground:
        pos, payout, _ = stack(machine["drop"], "drop")
        loaded[pos] = " ".join(map(str, pos))
    x, y, z = pos
    near = f"type=minecraft:item,x={x},y={y},z={z},distance=..4"
    none = f"await-cmd 10 ^Test passed$ && execute unless entity @e[{near}]"
    one = r"await-cmd 20 ^Test passed\. Count: 1$ && execute if entity "
    drops = f"{one}@e[{near},nbt={{Item:{payout}}}]\n{one}@e[{near}]" if ground else none
    load = "await-cmd 30 ^Test passed$ && execute " + " ".join(f"if loaded {p}" for p in loaded.values())

    locations = dict.fromkeys([*before, *after, *partial])
    inventories = {}
    if machine.get("exact_slots"):
        inventories = dict.fromkeys((path for path, slot in locations if slot is not None), 0)
        if not inventories or any(path == base or path.startswith(base + "[")
                                  for path, slot in locations if slot is None for base in inventories):
            raise ValueError("exact_slots needs sparse inventories without positional aliases")

    def observe(image, label=None):
        checks = []
        counts = inventories.copy()
        for key in locations:
            path, slot = key
            match = image.get(key, "")
            if match and path in counts:
                counts[path] += 1
            if slot is not None:
                # Sparse saved inventories are keyed by Slot, not list index.
                fields = "," + match[1:-1] if match else ""
                path += f"[{{Slot:{slot}b{fields}}}]"
            else:
                path += match
            checks.append(("if" if match else "unless") + " data " + path)
        # Matching each distinct Slot proves a lower bound. Reject the first
        # surplus entry too, including duplicates hidden under unrelated slots.
        checks.extend(f"unless data {path}[{n}]" for path, n in counts.items())
        if guard:
            checks.append(guard)
        if label:
            if image is after and settled_guard:
                checks.append(settled_guard)
            # Each phase has its own response so a late reply cannot verify another phase.
            marker = f"moddedmc:machine-{label}"
            checks.extend([f"unless entity @e[{near}]", f"run data get storage {marker}"])
            return f"await-cmd 20 ^Storage {marker} has the following contents: && execute " + " ".join(checks)
        return "await-cmd 20 ^Test passed$ && execute " + " ".join(checks)

    if "checkpoint" in machine:
        if any(slot is None for _, slot in locations):
            raise ValueError("expected explicit checkpoint inventory slots")
        return checkpoint_case(row, load, observe(before, "ready"), observe(partial, "partial"),
                               observe(partial, "restored"), observe(after, "done"), observe(after, "reloaded"))
    ready = f"{observe(before)}\n{none}"
    done = f"{observe(after)}\n{drops}"
    # The preimage is frozen by the fixture before setup is saved. The first
    # recovery boot must inspect the journal decision before allowing a retry.
    return render(dict(name=row["name"], mods=row["mods"], drop=ground,
                       prepare=f"{row['prepare'].strip()}\n{ready}",
                       success=f"{load}\n{done}",
                       before=f"{load}\n{ready}\ncmd tick unfreeze\n{done}",
                       after=f"{load}\n{observe(after)}\ncmd tick unfreeze\n{done}"),
                  settled=f"{load}\n{done}", automatic=True)


def handoff_cases(row):
    """Verify a named source and recipient in the same decision as an ownership change."""
    steps = ("load", "prepare", "trigger", "success", "before", "after")
    if (set(row) != {"name", "mods", "handoff", *steps}
            or any(not isinstance(row[k], str) or not row[k].strip() for k in steps)):
        raise ValueError("expected handoff packages, setup, action and both owner observations")
    handoff = row["handoff"]
    if not isinstance(handoff, dict) or set(handoff) != {"source", "recipient", "totals", "amount", "query", "reply"}:
        raise ValueError("invalid handoff fields")
    source, recipient = handoff["source"], handoff["recipient"]
    if (not all(isinstance(name, str) and re.fullmatch(r"[a-zA-Z0-9_]{1,16}", name)
                for name in (source, recipient)) or source.lower() == recipient.lower()):
        raise ValueError("expected two distinct player names")
    totals, amount = handoff["totals"], handoff["amount"]
    if (not isinstance(totals, list) or len(totals) != 2
            or any(type(n) is not int or not 0 <= n < 2**31 for n in totals)
            or type(amount) is not int or not 0 < amount <= totals[0] or totals[1] + amount >= 2**31):
        raise ValueError("handoff must conserve two nonnegative account totals")
    query, reply = handoff["query"], handoff["reply"]
    if (not isinstance(query, str) or len(query) > 128
            or not re.fullmatch(r"[a-zA-Z0-9_:-]+(?: [a-zA-Z0-9_-]+){0,7}", query)
            or not isinstance(reply, str) or len(reply) > 128 or not reply.isprintable()
            or reply.count("{player}") != 1 or reply.count("{count}") != 1
            or re.search(r"[{}]", reply.replace("{player}", "").replace("{count}", ""))):
        raise ValueError("expected a count command and literal {player} and {count} reply")
    trigger = row["trigger"].strip()
    if (not trigger.isprintable() or not re.fullmatch(r"bot cmd \S.* \{recipient\}", trigger)
            or trigger.count("{recipient}") != 1):
        raise ValueError("handoff requires one local command ending in {recipient}")
    action = trigger.replace("{recipient}", recipient)
    for field in steps:
        if re.search(r"^\s*(?:botstart|bot\s+quit)\b", row[field], re.I | re.M):
            raise ValueError("the handoff generator manages both player sessions")
        if any(line.split() == action.split() for line in row[field].splitlines()):
            raise ValueError("the handoff action belongs only in the trigger")
    for field in ("before", "after", "success"):
        if not re.search(r"^\s*(?:await-cmd|await|expect|bot expect)\s", row[field], re.M):
            raise ValueError(f"{field}: expected a gameplay observation in addition to the counts")

    def accounts(counts):
        result = [f"botselect {source}"]
        for name, count in zip((source, recipient), counts):
            message = reply.replace("{player}", name).replace("{count}", str(count))
            result += [f"bot cmd {query} {name}", rf"await 15 ^\[bot\] chat: {re.escape(message)}$"]
        return "\n".join(result)

    load = [row["load"].strip()]
    for name in (source, recipient):
        load += [f"botstart {name}", rf"await 45 \[bot\] joined as {name}\b",
                 "bot physics manual", r"await 10 \[bot\] did: physics manual"]
    load.append(f"botselect {source}")
    start = "\n".join(load)
    finish = f"botselect {recipient}\nbot quit\nbotselect {source}\nbot quit"
    before = accounts(totals)
    after = accounts([totals[0] - amount, totals[1] + amount])
    # The trigger is issued once. In particular, never repeat it on a recovery boot.
    return render(dict(
        name=row["name"], mods=row["mods"],
        prepare="\n".join((start, row["prepare"].strip(), before, finish)),
        trigger="\n".join((start, row["before"].strip(), before, action)),
        success="\n".join((row["success"].strip(), after, finish)),
        before="\n".join((start, row["before"].strip(), before, finish)),
        after="\n".join((start, row["after"].strip(), after, finish)),
    ))


def render(row, *, settled=None, automatic=False):
    """Only local fixtures supply commands. Never take executable steps from release metadata."""
    if "unattended" in row:
        from port_unattended_recovery import unattended
        case = dict(row)
        options = case.pop("unattended")
        if set(case) != {"name", "mods", "prepare", "trigger", "before", "after", "settled", "success"}:
            raise ValueError("unattended recovery requires a plain manual transfer with settled observations")
        cases = render(case, settled=settled, automatic=automatic)  # Validate all ordinary phases first.
        cases[f"{case['name']}-unattended-before-transfer-commit.txt"] = encode_steps(
            unattended(case, options, package_line(case)))
        return cases
    manual_retry = "settled" in row
    observations = ("before", "after", "success")
    if manual_retry:
        if (automatic or settled is not None
                or set(row) != {"name", "mods", "prepare", "trigger", *observations, "settled"}):
            raise ValueError("settled steps require one plain, manually triggered transfer")
        observations += ("settled",)
    if "handoff" in row:
        return handoff_cases(row)
    if "menu" in row:
        return menu_cases(row)
    if "trade" in row:
        from port_trade_checks import trade_checks
        return {name: encode_steps(steps) for name, steps in trade_checks(row, player_item_checks).items()}
    if "result" in row:
        return result_cases(row)
    if "break_inventory" in row:
        return break_inventory_cases(row)
    if "block_use_guard" in row:
        from port_guarded_block_use import guarded_use_cases
        return guarded_use_cases(row)
    if "use_item" in row:
        from port_use_checks import use_checks
        return use_checks(row)
    if "delivery" in row:
        return delivery_cases(row)
    if "carried_result" in row:
        from port_carried_result import carried_cases
        cell_checks(row.get("cells"))
        return {path: raw for case in carried_cases(row) for path, raw in render(case).items()}
    if "portable" in row:
        return portable_cases(row)
    if "fluid_cell" in row:
        return fluid_cell_cases(row)
    if "hopper" in row:
        return hopper_cases(row)
    if "machine" in row:
        return machine_cases(row)
    if (set(row) - {"name", "mods", "prepare", "trigger", "before", "after", "success", "drop",
                    "names", "balances", "cells", "player_items", "load", "resume", "reverse_trigger", "settled"}
            or type(row.get("drop", False)) is not bool):
        raise ValueError("expected a case name and native packages")
    mods = package_line(row)
    points = ("normal", *TRANSFER, *(DROP if row.get("drop") else ()))
    names = row.get("names", {})
    if not isinstance(names, dict) or not names.keys() <= set(points):
        raise ValueError("unknown recovery boundary")
    checks = balance_checks(row["balances"]) if "balances" in row else {}
    for key, generate_checks in (("cells", cell_checks), ("player_items", player_item_checks)):
        if key in row:
            for phase, steps in generate_checks(row[key]).items():
                checks[phase] = "\n".join(filter(None, (checks.get(phase), steps)))
    if checks and checks["before"] == checks["after"]:
        raise ValueError("expected a change to the observed inventory or world")
    resume = row.get("resume", False)
    load = row.get("load", "")
    if (not checks and ("load" in row or "resume" in row)) or not isinstance(load, str) or type(resume) is not bool:
        raise ValueError("expected generated checks, load steps and a boolean resume flag")

    def join(*parts):
        return "\n".join(part.strip() for part in parts if part.strip())

    quit_player = ""
    if "player_items" in row:
        load = join(load, "botstart tester", r"await 30 \[bot\] joined as tester")
        quit_player = "bot quit"

    blocks = {}
    for field in ("prepare", "trigger", *observations):
        if automatic and field == "trigger":
            continue
        source = row.get(field, "")
        if not isinstance(source, str) or (not source.strip() and (not checks or field in ("prepare", "trigger"))):
            raise ValueError(f"missing {field} steps")
        if checks:
            if field == "trigger":
                source = join(load, checks["before"], source)
            elif field == "prepare":
                source = join(load, source, checks["before"], quit_player)
            elif field == "success":
                source = join(source, checks["after"], quit_player)
            else:
                source = join(load, source, checks[field])
        blocks[field] = fixture_steps(field, source)
        if manual_retry and re.search(r"^\s*cmd\s+/?tick\b", source, re.I | re.M):
            raise ValueError(f"{field}: the generator controls the frozen observation")
    for field in observations:
        if not re.search(r"^\s*(?:await-cmd|await|expect|bot expect)\s", blocks[field], re.M):
            raise ValueError(f"{field}: expected an observation")
    if manual_retry:
        settled = blocks["settled"]
    result = {}
    for point in points:
        suffix = names.get(point, point.removeprefix("host_").replace("_", "-"))
        if not isinstance(suffix, str) or not re.fullmatch("[a-z0-9][a-z0-9_-]{0,62}", suffix):
            raise ValueError(f"invalid suffix for {point}")
        path = f"{row['name']}-{suffix}.txt"
        if path in result:
            raise ValueError(f"duplicate scenario {path}")
        steps = [mods, "start", blocks["prepare"], "cmd save-all flush", "await 30 Saved the game", "stop", ""]
        if point == "normal":
            steps.append("start")
            if not automatic:
                steps.append(blocks["trigger"])
            steps.extend([blocks["success"], "stop"])
        elif automatic:
            # A force-loaded machine can commit before the first command is read.
            steps.extend([f"recover-crash {point}", "await-crash 60", "expect Started server",
                          f"expect injected process termination at {point}"])
        else:
            steps.extend([f"start-crash {point}", blocks["trigger"], "await-crash",
                          f"expect injected process termination at {point}"])
        outcome = blocks["before" if point == TRANSFER[0] else "after"]
        if manual_retry:
            # A player can start a visit whose first journal decision is only
            # part of the action. Inspect that decision before a live retry.
            frozen = settled if point == "normal" else outcome
            outcome = join(frozen, "cmd tick unfreeze", settled)
        # The second boot detects a decision or ground output replayed after acknowledgement.
        for boot in range(2):
            # Auto-transfers may resume before the first console command.
            steps.extend(["", "start frozen" if settled is not None and not boot else "start"])
            if resume:
                # A powered-down machine can retry as soon as the chunk ticks.
                # Observe the saved decision first, then require exactly one live result.
                steps.extend(["cmd tick freeze", outcome, "cmd tick unfreeze", "wait 1", checks["after"]])
                outcome = blocks["after"]
            else:
                steps.append(outcome)
                if settled is not None:
                    outcome = settled
            if quit_player:
                steps.append(quit_player)
            steps.append("stop")
        steps.append(r"reject-log (?i)panicked|failed to commit|failed.*recovery|malformed durable world-drop|\[bot\] error:|That position is not loaded")
        result[path] = encode_steps(steps)
    if "reverse_trigger" in row:
        if not checks or automatic or settled or resume or row.get("drop") or "names" in row:
            raise ValueError("reverse_trigger requires reversible manual checks")
        # Save the forward result as setup, then inject only during its inverse.
        reverse = dict(row, name=f"{row['name']}-reverse",
                       prepare=join(row["prepare"], checks["before"], row["trigger"], row.get("success", "")),
                       trigger=row["reverse_trigger"], success=row.get("before", ""),
                       before=row.get("after", ""), after=row.get("before", ""))
        del reverse["reverse_trigger"]
        for key in ("cells", "player_items", "balances"):
            if key in row:
                reverse[key] = [dict(r, before=r["after"], after=r["before"]) for r in row[key]]
        result.update(render(reverse))
    return result


def encode_steps(steps):
    body = ("\n".join(steps) + "\n").encode()
    return b"# Generated by scripts/port_recovery.py " + hashlib.sha256(body).hexdigest().encode() + b"\n" + body


def generate(spec, output, write):
    cases = render(tomllib.loads(safe_path(spec).read_text(encoding="utf-8-sig")))
    changed = {}
    for name, raw in cases.items():
        path = safe_path(output / name)
        if path.exists():
            old = path.read_bytes().replace(b"\r\n", b"\n")
            if old == raw:
                continue
            header, _, body = old.partition(b"\n")
            if write and header != b"# Generated by scripts/port_recovery.py " + hashlib.sha256(body).hexdigest().encode():
                raise ValueError(f"{path}: refusing to overwrite a manual or edited scenario")
        changed[path] = raw
    if write:
        write_files(changed)
    return sorted(p.name for p in changed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    try:
        changed = generate(args.fixture, args.out, args.write)
        for name in changed:
            print(name)
        print(f"{len(changed)} scenario changes")
        return int(not args.write and bool(changed))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
