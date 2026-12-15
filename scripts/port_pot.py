"""Generate timed cooking checks against Farmer's Delight's native six-slot pot."""

from collections import defaultdict

from port_cooking import sprint
from port_crafting import ingredient, simple_result

TYPE = "farmersdelight:cooking"


def example(spec, tags):
    from port_recipe_probe import alternatives

    # Keep the full ingredient in the resource. Choose just one stack for this
    # trial, including repeated ingredients in separate slots.
    avoid = ()
    if isinstance(spec, dict) and spec.get("type") == "neoforge:difference":
        if set(spec) != {"type", "base", "subtracted"}:
            raise ValueError("extended difference ingredient")
        avoid = alternatives(spec["subtracted"]).split(",")
        if any(choice.startswith("#") for choice in avoid):
            raise ValueError("review subtracted tag")
        spec = spec["base"]
    if isinstance(spec, dict) and spec.get("type") == "neoforge:compound":
        if set(spec) != {"type", "children"} or not isinstance(spec["children"], list):
            raise ValueError("extended compound ingredient")
        spec = spec["children"]
    error = "no usable cooking ingredient"
    for choice in alternatives(spec).split(","):
        try:
            stack = ingredient(choice, tags, avoid=avoid)
            if stack not in avoid:
                return stack
        except ValueError as exc:
            error = str(exc)
    raise ValueError(error)


def case_for(value, tags):
    if not isinstance(value, dict) or value.get("type") != TYPE:
        raise ValueError("choose a Farmer's Delight cooking recipe")
    if value.keys() - {"type", "group", "recipe_book_tab", "ingredients", "result", "container",
                       "experience", "cookingtime"}:
        raise ValueError("extended pot recipe")
    if not isinstance(value.get("group", ""), str) or value.get("recipe_book_tab", "misc") not in (
            "meals", "drinks", "misc"):
        raise ValueError("unknown pot recipe group or tab")
    ticks, xp = value.get("cookingtime", 200), value.get("experience", 0)
    if type(ticks) is not int or not 1 <= ticks <= 32767:
        raise ValueError("unsupported pot cooking time")
    if type(xp) not in (int, float) or not 0 <= xp <= 3.4028235e38:
        raise ValueError("invalid pot experience")
    inputs = value.get("ingredients")
    if not isinstance(inputs, list) or not 1 <= len(inputs) <= 6:
        raise ValueError("expected one to six pot inputs")
    output, count = simple_result(value)
    if "id" not in value["result"]:
        raise ValueError("pot result requires id")
    case = dict(machine=TYPE, ticks=ticks, inputs=[example(spec, tags) for spec in inputs],
                output=output, count=count)
    if "container" in value:
        container, amount = simple_result({"result": value["container"]})
        if "id" not in value["container"] or amount != 1:
            raise ValueError("expected one serving container")
        case["container"] = container
    return case


def pot_steps(cases):
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    yield "cmd fill 0 151 0 15 151 15 minecraft:stone"
    groups = defaultdict(list)
    for case in cases:
        groups[case["ticks"]].append(case)
    positions = [(x, z) for z in range(3, 16, 3) for x in range(3, 16, 3)]
    for ticks, group in sorted(groups.items()):
        for start in range(0, len(group), len(positions)):
            yield "cmd fill 0 152 0 15 155 15 minecraft:air"
            before, after = [], []
            for (x, z), case in zip(positions, group[start:start + len(positions)]):
                pos = f"{x} 153 {z}"
                name = "# " + case["path"]
                slots = [f'{{Slot:{i}L,id:"{key}",count:1}}' for i, key in enumerate(case["inputs"])]
                if "container" in case:
                    slots.append(f'{{Slot:7L,id:"{case["container"]}",count:{case["count"]}}}')
                inventory = 'Inventory:{Size:9L,Items:[' + ",".join(slots) + ']}'
                block = "farmersdelight:cooking_pot[facing=north,support=tray,waterlogged=false]"
                yield name
                yield f"cmd setblock {x} 152 {z} minecraft:campfire[lit=true]"
                yield f"cmd setblock {pos} {block}{{{inventory}}}"
                check = f"await-cmd 3 ^Test passed$ && execute if data block {pos} "
                progress = f"CookTime:{ticks-1},CookTimeTotal:{ticks}," if ticks > 1 else ""
                before.extend([name, check + f"{{{progress}{inventory}}}"
                               f" unless data block {pos} Inventory.Items[{{Slot:6L}}]"
                               f" unless data block {pos} Inventory.Items[{{Slot:8L}}]"])
                # Without an explicit container the output's crafting remainder
                # decides whether it waits in the meal slot or is served directly.
                slot = "Slot:8L," if "container" in case else ""
                result = f'{{{slot}id:"{case["output"]}",count:{case["count"]}}}'
                used = f'RecipesUsed:{{"{case["recipe"]}":1}}'
                after.extend([name, check + f"{{CookTime:0,{used},Inventory:{{Items:[{result}]}}}}"
                              f" unless data block {pos} Inventory.Items[1]"])
                if "container" not in case:
                    after.append(rf"await-cmd 3 has the following block data: [68]L$ && "
                                 f"data get block {pos} Inventory.Items[0].Slot")
            if ticks > 1:
                yield from sprint(ticks - 1)
            yield from before
            yield from sprint(1)
            yield from after
    yield "cmd tick unfreeze"
