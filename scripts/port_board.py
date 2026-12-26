"""Generate Survival trials for deterministic or explicitly sampled cutting board recipes."""

import re

from port_crafting import item, simple_result
from port_pot import example

TYPE = "farmersdelight:cutting"
MAX_CASE_ROLLS = 256
MAX_BOARD_ROLLS = 512


def normalize(value):
    """Legacy ChanceResult puts the count next to the item ID, outside the stack."""
    rows = value.get("result")
    if not isinstance(rows, list) or not any(isinstance(r, dict) and isinstance(r.get("item"), str) for r in rows):
        return value
    results = []
    for row in rows:
        if (not isinstance(row, dict) or not isinstance(row.get("item"), str)
                or row.keys() - {"item", "count", "chance"}):
            raise ValueError("mixed or extended legacy cutting result")
        chance = row.get("chance", 1)
        if type(chance) not in (int, float) or not 0 <= chance <= 1:
            raise ValueError("invalid cutting chance")
        key, count = simple_result({"result": {k: v for k, v in row.items() if k != "chance"}})
        result = {"item": {"id": key, "count": count}}
        if "chance" in row:
            result["chance"] = chance
        results.append(result)
    return dict(value, result=results)


def tool_stack(spec, tags):
    # The native board cannot evaluate a Java ability. An independently
    # declared tag or item in the same alternatives can still be exercised.
    choices = spec if isinstance(spec, list) else [spec]
    if not 1 <= len(choices) <= 256:
        raise ValueError("expected a cutting tool")
    direct = []
    for choice in choices:
        if isinstance(choice, dict) and choice.get("type") == "farmersdelight:item_ability":
            if (set(choice) != {"type", "action"} or not isinstance(choice["action"], str)
                    or not choice["action"]):
                raise ValueError("invalid cutting ability")
        else:
            direct.append(choice)
    if not direct:
        raise ValueError("requires a cutting tool ability")
    return example(direct, tags)


def input_pair(value, tags):
    inputs = value.get("ingredients")
    if not isinstance(inputs, list) or len(inputs) != 1:
        raise ValueError("expected one cutting input")
    return example(inputs[0], tags), tool_stack(value.get("tool"), tags)


def dependency_inputs(dependencies, tags):
    # Boards do not record a recipe ID. The same input and tool can match
    # a dependency even when the first output looks right.
    pairs = {}
    for release in dependencies:
        for path, (value, _) in release.data.items():
            if (path.split("/")[1] != "recipe" or path in release.issues
                    or not isinstance(value, dict) or value.get("type") != TYPE or "neoforge:conditions" in value):
                continue
            try:
                key = input_pair(value, tags)
            except ValueError:
                continue
            pairs.setdefault(key, []).append(path)
    return pairs


def case_for(value, tags, competing, *, random_outputs=False):
    if not isinstance(value, dict) or value.get("type") != TYPE:
        raise ValueError("choose a Farmer's Delight cutting recipe")
    if value.keys() - {"type", "ingredients", "tool", "result", "sound", "group"}:
        raise ValueError("extended cutting recipe")
    if "sound" in value:
        sound = value["sound"]
        if not isinstance(sound, dict) or set(sound) != {"sound_id"}:
            raise ValueError("extended cutting sound")
        item(sound["sound_id"])
    results = value.get("result")
    if not isinstance(results, list) or not 1 <= len(results) <= 4:
        raise ValueError("expected one to four cutting results")
    source, tool = input_pair(value, tags)
    products = []
    rolls = 1
    if tool == source:
        raise ValueError("same cutting tool and input")
    for row in results:
        if not isinstance(row, dict) or row.keys() - {"item", "chance"}:
            raise ValueError("extended cutting result")
        chance = row.get("chance", 1)
        if (type(chance) not in (int, float) or not 0 < chance <= 1
                or chance != 1 and not random_outputs):
            raise ValueError("review chance cutting output")
        key, count = simple_result({"result": row.get("item")})
        if "id" not in row["item"] or key == tool or any(p["id"] == key for p in products):
            raise ValueError("expected distinct cutting results with IDs")
        product = dict(id=key, count=count)
        if chance != 1:
            # The released single-item shape does not require inferring whether a
            # multi-item stack is rolled as a whole or one unit at a time.
            if count != 1 or key == source:
                raise ValueError("review ambiguous or multi-item cutting bonus")
            from port_basin import sample_size
            rolls = max(rolls, sample_size(min(chance, 1 - chance)))
            if rolls > MAX_CASE_ROLLS:
                raise ValueError("cutting bonus sample exceeds the board budget")
            product["chance"] = chance
        products.append(product)
    if rolls > 1 and not any("chance" not in p for p in products):
        raise ValueError("sampling requires a guaranteed cutting output")
    if paths := competing.get((source, tool)):
        raise ValueError(f"review shared cutting input {source} with {tool}: {min(paths)}")
    case = dict(machine=TYPE, input=source, tool=tool, products=products)
    return dict(case, rolls=rolls) if rolls > 1 else case


def single_cut(case, pos, drops, wrong, *, wrong_tool, forced_fortune=False):
    source, tool = case["input"], case["tool"]
    yield f"cmd kill {drops}"
    yield "cmd clear crafter"
    for index, key in enumerate((source, wrong, tool)):
        if forced_fortune and index == 2:
            key += "[minecraft:enchantments={fortune:1}]"
        yield f"cmd item replace entity crafter hotbar.{index} with {key}"
    yield f'await-cmd 5 ^Test passed$ && execute if data entity crafter Inventory[{{Slot:2b,id:"{tool}"}}]'
    if forced_fortune:
        shown = re.escape(source.removeprefix("minecraft:"))
        yield f"bot expect inventory-within 8 slot 36 {source} 1"
        yield rf"await 10 ^\[bot\] expect inventory ok slot 36 {shown} 1$"
        yield ('await-cmd 5 following entity data: 1$ && data get entity crafter '
               'Inventory[{Slot:2b}].components."minecraft:enchantments"."minecraft:fortune"')
    yield "bot hotbar 0"
    yield f"bot use {pos} up"
    stored = f'if data block {pos} Inventory.Items[{{id:"{source}",count:1}}]'
    yield f"await-cmd 5 ^Test passed$ && execute {stored} unless data entity crafter Inventory[{{Slot:0b}}]"
    if wrong_tool:
        yield "bot hotbar 1"
        yield f"bot use {pos} up"
        yield r"await 5 \[bot\] chat: .*This tool doesn't work on this item"
        yield f"await-cmd 5 ^Test passed$ && execute {stored} unless entity {drops}"
    yield "bot hotbar 2"
    yield f"bot use {pos} up"
    yield ('await-cmd 5 has the following entity data: 1$ && data get entity crafter '
           'Inventory[{Slot:2b}].components."minecraft:damage"')
    yield f"await-cmd 5 ^Test passed$ && execute unless data block {pos} Inventory.Items[0]"
    if forced_fortune:
        # Check each roll before teleport. Moving stacks can drift out of pickup range.
        for product in case["products"]:
            stack = '{id:"%s",count:%d}' % (product["id"], product["count"])
            landed = drops[:-1] + ",nbt={Item:" + stack + ",OnGround:1b}]"
            yield rf"await-cmd 5 ^Test passed\. Count: 1$ && execute if entity {landed}"
    yield f"cmd execute as {drops} run tp @s crafter"
    for product in case["products"]:
        if "chance" not in product:
            yield (f'await-cmd 5 ^Found {product["count"]} matching item && '
                   f'clear crafter {product["id"]} 0')


def board_steps(cases, *, forced_fortune=False):
    if forced_fortune and len(cases) > MAX_BOARD_ROLLS:
        raise ValueError("more than 512 forced Fortune board cuts; narrow the selection")
    if forced_fortune and any(
        "rolls" in case or any("chance" in product for product in case["products"])
        for case in cases
    ):
        raise ValueError("forced Fortune requires deterministic board cuts, not sampled payouts")
    if sum(case["rolls"] for case in cases if "rolls" in case) > MAX_BOARD_ROLLS:
        raise ValueError("more than 512 sampled board cuts; narrow the selection")
    pos = "4 152 4"
    board = "farmersdelight:cutting_board[facing=north,waterlogged=false]"
    drops = "@e[type=minecraft:item,x=4.5,y=152,z=4.5,distance=..6]"
    yield "cmd fill 1 151 1 8 151 8 minecraft:stone"
    yield "cmd fill 1 152 1 8 155 8 minecraft:air"
    yield "cmd gamemode survival crafter"
    yield f"cmd setblock {pos} {board}"
    if any("rolls" in case for case in cases):
        yield "cmd scoreboard objectives add port_board dummy"
    for index, case in enumerate(cases):
        source, tool = case["input"], case["tool"]
        used = {source, tool, *(p["id"] for p in case["products"])}
        wrong = next(key for key in ("minecraft:stick", "minecraft:feather", "minecraft:paper",
                                     "minecraft:flint", "minecraft:coal", "minecraft:bone", "minecraft:diamond")
                     if key not in used)
        yield f'# {case["path"]}'
        if "rolls" not in case:
            yield from single_cut(case, pos, drops, wrong, wrong_tool=True, forced_fortune=forced_fortune)
            continue
        rolls = case["rolls"]
        bonuses = {f"#cut{index}_{slot}": p["id"] for slot, p in enumerate(case["products"]) if "chance" in p}
        for counter in bonuses:
            yield f"cmd scoreboard players set {counter} port_board 0"
        for roll in range(rolls):
            yield f"# sample {roll + 1}/{rolls} for {case['path']}"
            yield from single_cut(case, pos, drops, wrong, wrong_tool=roll == 0)
            # The fixed products have reached the player. Wait for any bonus item
            # too before classifying the roll, without making it a mandatory drop.
            yield f"await-cmd 5 ^Test passed$ && execute unless entity {drops}"
            for counter, key in bonuses.items():
                stack = f'{{id:"{key}",count:1}}'
                yield (f"cmd execute if data entity crafter Inventory[{stack}] "
                       f"run scoreboard players add {counter} port_board 1")
            for key, count in [(p["id"], p["count"]) for p in case["products"]] + [(tool, 1), (wrong, 1)]:
                yield f"cmd clear crafter {key} {count}"
            # At most the listed payouts were removed. Duplicates, unlisted
            # payouts and unconsumed inputs must not disappear during cleanup.
            yield "await-cmd 5 ^Test passed$ && execute unless data entity crafter Inventory[0]"
        for counter in bonuses:
            # Presence alone would accept an implementation that always pays.
            yield f"await-cmd 5 ^Test passed$ && execute if score {counter} port_board matches 1..{rolls - 1}"
    if any("rolls" in case for case in cases):
        yield "cmd scoreboard objectives remove port_board"
