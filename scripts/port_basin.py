"""Translate Create basin recipe variants and exercise the results on powered machines."""

import json
import math
import re
from collections import Counter

from port_cooking import sprint
from port_crafting import ingredient, item

BASIN_TYPES = {"create:mixing", "create:compacting"}


def sample_size(chance):
    """Bound the chance of missing a particular product under independent rolls."""
    # Even a full stack at each of 256 grinding stations cannot witness rarer
    # rolls with this confidence. Bound the division for subnormal inputs too.
    if chance < -math.expm1(math.log(1e-10) / (64 * 256)):
        raise ValueError("very rare processing result")
    return math.ceil(math.log(1e-10) / math.log1p(-chance)) if chance < 1 else 1


def millibuckets(amount, bucket):
    if type(amount) is not int or type(bucket) is not int or min(amount, bucket) <= 0:
        raise ValueError("expected a positive fluid amount and bucket size")
    result, remainder = divmod(amount * 1000, bucket)
    if remainder or result > 2**31 - 1:
        raise ValueError("fluid amount is not an exact representable number of millibuckets")
    return result


def paint(value, fluid):
    # Steam 'n' Rails writes the paint color as compound JSON on inputs and SNBT on outputs.
    if isinstance(value, str) and (match := re.fullmatch(r'\{Color:"([a-z_]+)"\}', value)):
        value = {"Color": match[1]}
    if (fluid != "railways:paint" or not isinstance(value, dict) or value.keys() != {"Color"}
            or not isinstance(value["Color"], str) or not re.fullmatch("[a-z_]{1,64}", value["Color"])):
        raise ValueError("unrecognized fluid NBT")
    return value


NEO_FLUID_INPUTS = {"neoforge:single", "neoforge:tag", "neoforge:components"}


def neo_id(name):
    if not isinstance(name, str):
        raise ValueError("expected a fluid identifier")
    return item(name if ":" in name else "minecraft:" + name)


def component_holders(value):
    if isinstance(value, str):
        return "#" + neo_id(value[1:]) if value.startswith("#") else neo_id(value)
    if not isinstance(value, list) or not value:
        raise ValueError("expected a fluid, nonempty fluid list or fluid tag")
    return [neo_id(v) for v in value]


def convert_fluid(stack, output=False, bucket=1000):
    if not isinstance(stack, dict):
        raise ValueError("expected a fluid stack")
    fields = stack.copy()
    kind = fields.get("type")
    if not output and isinstance(kind, str) and kind in NEO_FLUID_INPUTS:
        # The flat NeoForge codec defaults in mB, unlike fluid outputs and Fabric inputs.
        if bucket != 1000:
            raise ValueError("NeoForge sized fluid input requires millibuckets")
        fields.setdefault("amount", 1000)
    if "railways:amount" in fields:
        amount = millibuckets(fields.pop("railways:amount"), fields.pop("railways:amount:unit", None))
    else:
        if bucket is None:
            raise ValueError("confirm Fabric fluid units with --basin-bucket")
        amount = millibuckets(fields.pop("amount", None), bucket)
    kind = fields.pop("type", None)
    if "fluidTag" in fields:
        if kind is not None or output or "tag" in fields:
            raise ValueError("unexpected fluid tag")
        kind = "fluid_tag"
        fields["tag"] = fields.pop("fluidTag")
    if kind == "neoforge:components" and not output:
        holders = component_holders(fields.pop("fluids", None))
        if not isinstance(fields.get("components"), dict):
            raise ValueError("expected a required fluid component predicate")
        result = {"type": kind, "fluids": holders, "amount": amount, "components": fields.pop("components")}
        if "strict" in fields:
            strict = fields.pop("strict")
            if type(strict) is not bool:
                raise ValueError("expected a boolean strict fluid predicate")
            result["strict"] = strict
    elif kind in ("fluid_tag", "neoforge:tag") and not output:
        tag = neo_id(fields.pop("tag", None))
        result = {"type": kind, "tag": tag, "amount": amount}
    elif kind in (None, "fluid_stack", "neoforge:single"):
        key = "id" if output and "id" in fields else "fluid"
        fluid = neo_id(fields.pop(key, None))
        if fluid == "minecraft:empty":
            raise ValueError("empty fluid is not an input or product")
        result = ({"id": fluid, "amount": amount} if output
                  else {"type": kind or "fluid_stack", "fluid": fluid, "amount": amount})
        if fields.get("nbt") == {}:
            fields.pop("nbt")
        elif "nbt" in fields:
            result["components"] = paint(fields.pop("nbt"), fluid)
    else:
        raise ValueError("unrecognized fluid type")
    if "components" in fields and "components" not in result and isinstance(fields["components"], dict):
        result["components"] = fields.pop("components")
    if fields:
        raise ValueError("unrecognized fluid fields")
    return result


def convert_result(stack, *, bucket=1000, weighted=False, item_components=False):
    if not isinstance(stack, dict):
        raise ValueError("expected an item or fluid result")
    if stack.keys() & {"amount", "railways:amount", "fluid"}:
        return convert_fluid(stack, output=True, bucket=bucket)
    result = stack.copy()
    if "item" in result:
        if "id" in result:
            raise ValueError("ambiguous result stack")
        wrapped = result.pop("item")
        if isinstance(wrapped, str):
            wrapped = {"id": wrapped}
        if not isinstance(wrapped, dict) or wrapped.keys() & result.keys():
            raise ValueError("ambiguous result stack")
        result.update(wrapped)
    item(result.get("id"))
    allowed = {"id", "count", "chance"}
    if item_components:
        allowed.add("components")
        if "components" in result and not isinstance(result["components"], dict):
            raise ValueError("expected an item component patch")
    if result.keys() - allowed:
        raise ValueError("unrecognized item result fields")
    count = result.get("count", 1)
    chance = result.get("chance", 1)
    if (type(count) is not int or not 1 <= count <= 99
            or type(chance) not in (int, float) or not 0 <= chance <= (3.40282346e38 if weighted else 1)):
        raise ValueError("invalid item result count or chance")
    return result


def normalize(value, basin_bucket=None, *, inline_bucket=1000):
    if (not isinstance(value, dict) or not isinstance(value.get("type"), str)
            or value["type"] not in BASIN_TYPES):
        raise ValueError("expected a Create basin recipe")
    fields = value.copy()
    inputs = fields.pop("ingredients", [])
    fluids = fields.pop("fluid_ingredients", [])
    results = fields.pop("results", None)
    if not (isinstance(inputs, list) and isinstance(fluids, list) and isinstance(results, list) and results):
        raise ValueError("expected ingredient and result lists")
    if fields.keys() - {"type", "heat_requirement", "heatRequirement", "processing_time", "processingTime"}:
        raise ValueError("unsupported basin recipe fields")
    for old, new in (("heatRequirement", "heat_requirement"), ("processingTime", "processing_time")):
        if old in fields:
            if new in fields:
                raise ValueError("ambiguous basin recipe fields")
            fields[new] = fields.pop(old)
    if fields.get("heat_requirement", "none") not in ("none", "heated", "superheated", "cooled", "frozen"):
        raise ValueError("invalid heat requirement")
    duration = fields.get("processing_time", 0)
    if type(duration) is not int or not 0 <= duration <= 2**31 - 1:
        raise ValueError("invalid processing time")
    target = []
    items = 0
    for entry in inputs:
        if isinstance(entry, dict) and (entry.keys() & {"railways:amount", "fluid", "fluidTag", "amount"}
                                        or isinstance(entry.get("type"), str) and entry["type"] in NEO_FLUID_INPUTS):
            target.append(convert_fluid(entry, bucket=inline_bucket))
            continue
        if isinstance(entry, str):
            item(entry.removeprefix("#"))
        elif isinstance(entry, dict) and entry.keys() in ({"item"}, {"tag"}):
            item(next(iter(entry.values())))
        elif (isinstance(entry, dict) and entry.keys() == {"type", "tag"}
              and entry["type"] == "neoforge:block_tag"):
            if item(entry["tag"]) == "minecraft:convertable_to_mud":
                entry = dict(entry, tag="minecraft:convertible_to_mud")
        else:
            raise ValueError("unsupported item ingredient")
        items += 1
        target.append(entry)
    if fluids and basin_bucket is None:
        raise ValueError("unknown units for separate fluid ingredients")
    target.extend(convert_fluid(f, bucket=basin_bucket) for f in fluids)
    if not target or items > 64 or len(target) - items > 2:
        raise ValueError("unsupported basin input size")
    return dict(fields, ingredients=target, results=[convert_result(stack, bucket=inline_bucket) for stack in results])


def example_fluid(entry, tags):
    if "fluid" in entry:
        return entry["fluid"]
    if "fluids" in entry:
        holders = entry["fluids"]
        if isinstance(holders, list):
            return holders[0]
        if not holders.startswith("#"):
            return holders
        tag = holders[1:]
    else:
        tag = entry["tag"]
    if tag in tags:
        return ingredient("#" + tag, tags)
    if tag in ("minecraft:water", "minecraft:lava"):
        return tag
    raise ValueError(f"supply --fluid {tag}=<fluid>")


def case_for(value, tags, fluid_tags, block_tags):
    recipe = normalize(value)
    heat = recipe.get("heat_requirement", "none")
    if heat not in ("none", "heated", "superheated"):
        raise ValueError("custom cooling source")
    if recipe.get("processing_time", 0) > 500:
        raise ValueError("long processing time")
    products, liquids, random_items = [], [], []
    rolls = 1
    for output in recipe["results"]:
        if output.get("chance", 1) != 1:
            if "amount" in output:
                raise ValueError("random basin fluid")
            random_items.append(output["id"])
            rolls = max(2, rolls, sample_size(output["chance"]))
            if rolls > 256:
                raise ValueError("basin sample exceeds the machine budget")
        if "amount" in output:
            if "components" in output:
                paint(output["components"], output["id"])
            liquids.append(output)
        else:
            products.append({"Slot": len(products), "id": output["id"], "count": output.get("count", 1)})
    if (len(products) > 9 or len(liquids) > 2 or any(p["count"] > 64 for p in products)
            or len({p["id"] for p in products + liquids}) != len(products) + len(liquids)):
        raise ValueError("ambiguous or oversized basin result")
    items, fluids = Counter(), []
    for entry in recipe["ingredients"]:
        if isinstance(entry, dict) and entry.get("type") == "neoforge:block_tag":
            items[ingredient("#" + entry["tag"], block_tags)] += 1
            continue
        if not isinstance(entry, dict) or "amount" not in entry:
            items[ingredient(entry, tags)] += 1
            continue
        stack = {"id": example_fluid(entry, fluid_tags), "amount": entry["amount"]}
        if "components" in entry:
            stack["components"] = (entry["components"] if entry.get("type") == "neoforge:components"
                                   else paint(entry["components"], stack["id"]))
        fluids.append(stack)
    if len(items) > 9:
        raise ValueError("example needs more than nine basin item slots")
    if any(stack["amount"] > 1000 for stack in fluids + liquids):
        raise ValueError("fluid stack exceeds one basin tank")
    return dict(machine=recipe["type"], heat=heat, items=dict(items), fluids=fluids,
                products=products, liquids=liquids, rolls=rolls, random_items=random_items)


def basin_steps(cases):
    # Keep the machines far enough apart to avoid coupling neighboring kinetic networks.
    positions = [(x, z) for z in range(1, 16, 3) for x in range(2, 16, 3)]
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    machines = [(i, case) for i, case in enumerate(cases) for _ in range(case["rolls"])]
    if len(machines) > len(cases):
        yield "cmd scoreboard objectives add port_basin dummy"
    for start in range(0, len(machines), len(positions)):
        yield ""
        yield "cmd fill 0 151 0 15 155 15 minecraft:air"
        # Replacing a basin drops its contents. The next basin would collect
        # the previous recipe's output as soon as the world starts ticking.
        yield "cmd kill @e[type=minecraft:item,x=0,y=149,z=0,dx=15,dy=8,dz=15]"
        yield "cmd fill 3 151 1 5 151 4 minecraft:stone"
        setup, checks = [], []
        for (x, z), (index, case) in zip(positions, machines[start:start + len(positions)]):
            pos = f"{x} 152 {z}"
            if case["heat"] != "none":
                level = "kindled" if case["heat"] == "heated" else "seething"
                yield f"cmd setblock {x} 151 {z} create:blaze_burner[blaze={level},facing=north]"
            yield f"cmd setblock {pos} create:basin"
            if case["machine"] == "create:mixing":
                motor = f"{x-1} 153 {z}"
                yield f"cmd setblock {x} 154 {z} create:mechanical_mixer"
                yield f"cmd setblock {motor} create:creative_motor[facing=up]"
                yield f"cmd setblock {x-1} 154 {z} create:cogwheel[axis=y,waterlogged=false]"
            else:
                motor = f"{x-1} 154 {z}"
                yield f"cmd setblock {x} 154 {z} create:mechanical_press[facing=east]"
                yield f"cmd setblock {motor} create:creative_motor[facing=east]"
            stacks = [{"Slot": i, "id": key, "count": count} for i, (key, count) in enumerate(case["items"].items())]
            data = {"InputItems": {"Size": 9, "Items": stacks},
                    "InputTanks": [{"TankContent": {"Fluid": f}} for f in case["fluids"]]}
            setup += [f"cmd kinetics {motor} 128", f"cmd data merge block {pos} {json.dumps(data, separators=(',', ':'))}"]
            match = {}
            required = [p for p in case["products"] if p["id"] not in case["random_items"]]
            if required:
                # A missed drop shifts every later slot in the output inventory.
                if case["random_items"]:
                    required = [{"id": p["id"], "count": p["count"]} for p in required]
                match["OutputItems"] = {"Items": required}
            if case["liquids"]:
                match["OutputTanks"] = [{"TankContent": {"Fluid": f}} for f in case["liquids"]]
            result = f"if data block {pos} {json.dumps(match, separators=(',', ':'))}"
            empty = f"unless data block {pos} InputItems.Items[0] unless data block {pos} InputTanks[].TankContent.Fluid"
            checks.append(f'# {case["path"]}')
            if case["rolls"] > 1:
                # No output can be a valid roll. Require the complete input
                # first, then consumption on every run and a hit across runs.
                setup += [f"cmd execute if data block {pos} {json.dumps(data, separators=(',', ':'))}",
                          "await 3 ^Test passed$"]
                verify = f"{result} {empty}" if match else empty
                checks += [f"cmd execute {verify}", "await 3 ^Test passed$"]
                for slot, product in enumerate(case["products"]):
                    if product["id"] in case["random_items"]:
                        entry = f'{{id:"{product["id"]}",count:{product["count"]}}}'
                        checks.append(f"cmd execute if data block {pos} OutputItems.Items[{entry}] "
                                      f"run scoreboard players add #hit{index}_{slot} port_basin 1")
            else:
                checks += [f"cmd execute {result} {empty}", "await 3 ^Test passed$"]
        yield from sprint(5)
        yield from setup
        yield from sprint(210)
        yield from checks
    for index, case in enumerate(cases):
        for slot, product in enumerate(case["products"]):
            if product["id"] in case["random_items"]:
                yield f'# {case["path"]} {product["id"]}'
                yield f"cmd execute if score #hit{index}_{slot} port_basin matches 1.."
                yield "await 3 ^Test passed$"
    yield "cmd tick unfreeze"
