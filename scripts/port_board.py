"""Generate Survival trials for deterministic Farmer's Delight cutting board recipes."""

import re

from port_crafting import item, simple_result
from port_pot import example

TYPE = "farmersdelight:cutting"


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


def case_for(value, tags, competing):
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
    if tool == source:
        raise ValueError("same cutting tool and input")
    for row in results:
        if not isinstance(row, dict) or row.keys() - {"item", "chance"}:
            raise ValueError("extended cutting result")
        chance = row.get("chance", 1)
        if type(chance) not in (int, float) or chance != 1:
            raise ValueError("review chance cutting output")
        key, count = simple_result({"result": row.get("item")})
        if "id" not in row["item"] or key == tool or any(p["id"] == key for p in products):
            raise ValueError("expected distinct cutting results with IDs")
        products.append(dict(id=key, count=count))
    if paths := competing.get((source, tool)):
        raise ValueError(f"review shared cutting input {source} with {tool}: {min(paths)}")
    return dict(machine=TYPE, input=source, tool=tool, products=products)


def board_steps(cases, *, forced_fortune=False):
    pos = "4 152 4"
    board = "farmersdelight:cutting_board[facing=north,waterlogged=false]"
    drops = "@e[type=minecraft:item,x=4.5,y=152,z=4.5,distance=..6]"
    yield "cmd fill 1 151 1 8 151 8 minecraft:stone"
    yield "cmd fill 1 152 1 8 155 8 minecraft:air"
    yield "cmd gamemode survival crafter"
    yield f"cmd setblock {pos} {board}"
    for case in cases:
        source, tool = case["input"], case["tool"]
        used = {source, tool, *(p["id"] for p in case["products"])}
        wrong = next(key for key in ("minecraft:stick", "minecraft:feather", "minecraft:paper",
                                     "minecraft:flint", "minecraft:coal", "minecraft:bone", "minecraft:diamond")
                     if key not in used)
        yield f'# {case["path"]}'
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
            yield (f'await-cmd 5 ^Found {product["count"]} matching item && '
                   f'clear crafter {product["id"]} 0')
