"""Normalize and test single-item Create spout and drain recipes."""

import json
import re

from port_basin import convert_fluid, convert_result, example_fluid
from port_cooking import sprint
from port_crafting import ingredient, item

FILL = "create:filling"
DRAIN = "create:emptying"
TYPES = {FILL, DRAIN}


def normalize(value, bucket=1000):
    if (not isinstance(value, dict) or value.keys() != {"type", "ingredients", "results"}
            or not isinstance(value["type"], str) or value["type"] not in TYPES):
        raise ValueError("expected a Create filling or emptying recipe with no extra fields")
    fill = value["type"] == FILL
    inputs, results = value["ingredients"], value["results"]
    if (not isinstance(inputs, list) or len(inputs) != (2 if fill else 1)
            or not isinstance(results, list) or len(results) != (1 if fill else 2)):
        raise ValueError("expected one item exchange and one fluid stack")
    source = inputs[0]
    if isinstance(source, str):
        item(source.removeprefix("#"))
    elif isinstance(source, dict) and source.keys() in ({"item"}, {"tag"}):
        item(next(iter(source.values())))
    else:
        raise ValueError("unsupported transfer ingredient")
    products = [convert_result(row, bucket=bucket) for row in results]
    items = [row for row in products if "amount" not in row]
    if len(items) != 1 or items[0].get("chance", 1) != 1 or items[0].get("count", 1) != 1:
        raise ValueError("expected one deterministic container or product")
    if fill:
        fluid = convert_fluid(inputs[1], bucket=bucket)
        inputs = [source, fluid]
    else:
        fluid = next(row for row in products if "amount" in row)
    return dict(value, ingredients=inputs, results=products)


def case_for(value, tags, fluids):
    recipe = normalize(value)
    inputs, results = recipe["ingredients"], recipe["results"]
    output = next(row["id"] for row in results if "amount" not in row)
    source = ingredient(inputs[0], tags, avoid={output})
    if source == output:
        raise ValueError("indistinguishable transfer input and output")
    if recipe["type"] == FILL:
        stack = inputs[1]
        fluid = example_fluid(stack, fluids)
    else:
        stack = next(row for row in results if "amount" in row)
        fluid = stack["id"]
    if stack["amount"] > (1000 if recipe["type"] == FILL else 1500):
        raise ValueError("transfer amount exceeds the installed test tank")
    if "components" in stack and (recipe["type"] != FILL or stack.get("type") != "neoforge:components"):
        raise ValueError("no player example for this transfer component schema")
    case = dict(machine=recipe["type"], input=source, output=output, fluid=fluid, amount=stack["amount"])
    if "components" in stack:
        case["components"] = stack["components"]
    return case


def spout(case):
    fluid, amount = case["fluid"], case["amount"]
    source, output = case["input"], case["output"]

    def supply(count):
        if "components" in case:
            tank = json.dumps({"id": fluid, "amount": count, "components": case["components"]}, separators=(",", ":"))
        else:
            tank = f'{{id:"{fluid}",amount:{count}}}'
        return 'cmd data merge block 4 154 4 {Tanks:[{TankContent:{Fluid:' + tank + '}}]}'

    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    yield "cmd setblock 4 152 4 create:depot"
    yield "cmd setblock 4 154 4 create:spout"
    if amount > 1:
        yield supply(amount - 1)
    yield (f'cmd summon minecraft:item 4.5 153.25 4.5 {{Item:{{id:"{source}",count:1}},'
           'PickupDelay:32767s,Motion:[0.0d,0.0d,0.0d]}')
    yield from sprint(65)
    yield f'cmd execute if data block 4 152 4 {{HeldItem:{{Item:{{id:"{source}",count:1}}}}}}'
    yield "await 5 ^Test passed$"
    if amount > 1:
        yield "cmd data get block 4 154 4 Tanks[0].TankContent.Fluid.amount"
        yield f"await 5 block data: {amount - 1}$"
    yield supply(amount)
    yield from sprint(65)
    yield f'cmd execute if data block 4 152 4 {{HeldItem:{{Item:{{id:"{output}",count:1}}}}}}'
    yield "await 5 ^Test passed$"
    yield "cmd execute unless data block 4 154 4 Tanks[0].TankContent.Fluid"
    yield "await 5 ^Test passed$"
    yield "cmd tick unfreeze"
    yield "bot use 4 152 4 up main 0.5 0.5 0.5"
    yield f"await-cmd 10 Found 1 matching item && clear crafter {output} 0"
    yield "await-cmd 5 ^Test passed$ && execute unless data block 4 152 4 HeldItem.Item"


def drain(case):
    yield "cmd setblock 4 152 4 create:item_drain"
    yield f'cmd item replace entity crafter hotbar.0 with {case["input"]}'
    yield "await 5 Replaced a slot on crafter"
    yield "bot hotbar 0"
    yield "bot use 4 152 4 up main 0.5 0.5 0.5"
    yield f'await-cmd 10 Found 1 matching item && clear crafter {case["output"]} 0'
    yield f'await-cmd 5 No items were found && clear crafter {case["input"]} 0'
    yield (rf'await-cmd 5 create:item_drain.*Tank\({re.escape(case["fluid"])} '
           rf'{case["amount"]}/1500 mB\) && fluidpipe 4 152 4')


def steps(cases):
    for case in cases:
        yield "# " + case["path"]
        yield "cmd clear crafter"
        yield "cmd fill 4 152 4 4 154 4 minecraft:air"
        yield from (spout(case) if case["machine"] == FILL else drain(case))
    yield "cmd fill 4 152 4 4 154 4 minecraft:air"
