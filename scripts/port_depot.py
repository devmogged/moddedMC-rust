"""Compare deterministic Create processing results on powered depots and saws."""

import re
from collections import defaultdict

from port_basin import convert_fluid, convert_result
from port_cooking import sprint
from port_crafting import ingredient, item
from port_processing import stack_limits

HELD = {"create:deploying", "create:item_application"}
POLISH = "create:sandpaper_polishing"
TYPES = HELD | {"create:pressing", "create:cutting", POLISH}


def normalize_assembly(value, bucket, conditions):
    """Convert nested 1.20/1.21 assembly fields without flattening final result weights or stage ownership."""
    fields = value.copy()

    def rename(source, old, new):
        if old in source:
            if new in source:
                raise ValueError(f"ambiguous assembly field {new}")
            source[new] = source.pop(old)

    def item_stack(raw, *, final=False):
        out = convert_result(raw, weighted=final, item_components=True)
        if "amount" in out or not final and out.get("chance", 1) != 1:
            raise ValueError("expected a deterministic assembly stage item")
        return out

    rename(fields, "transitionalItem", "transitional_item")
    if (fields.keys() - conditions - {"type", "ingredient", "loops", "sequence", "transitional_item", "results"}
            or not {"ingredient", "sequence", "transitional_item", "results"} <= fields.keys()
            or type(fields.get("loops", 1)) is not int or fields.get("loops", 1) <= 0
            or not isinstance(fields["sequence"], list) or not 1 <= len(fields["sequence"]) <= 256
            or len(fields["sequence"]) * fields.get("loops", 1) > 2**31 - 1
            or not isinstance(fields["results"], list) or not 1 <= len(fields["results"]) <= 256):
        raise ValueError("review sequenced assembly fields, steps or loops")
    fields["transitional_item"] = item_stack(fields["transitional_item"])
    fields["results"] = [item_stack(raw, final=True) for raw in fields["results"]]
    # ProcessingOutput uses ExtraCodecs.POSITIVE_FLOAT here; the weights do not sum to one.
    if any(stack.get("chance", 1) <= 0 for stack in fields["results"]):
        raise ValueError("assembly output weight must be positive")

    shapes = {"create:pressing": (1, set()), "create:cutting": (1, {"processing_time"}),
              "create:deploying": (2, {"keep_held_item"}), "create:filling": (2, set()),
              "create_new_age:energising": (1, {"energy_needed"}),
              "createaddition:charging": (1, {"energy", "max_charge_rate"})}
    sequence = []
    for raw in fields["sequence"]:
        if not isinstance(raw, dict) or not isinstance(raw.get("type"), str) or raw["type"] not in shapes:
            raise ValueError("review unknown assembly processor")
        row = raw.copy()
        rename(row, "processingTime", "processing_time")
        rename(row, "keepHeldItem", "keep_held_item")
        inputs, extra = shapes[row["type"]]
        if (row.keys() - {"type", "ingredients", "results"} - extra
                or not isinstance(row.get("ingredients"), list) or len(row["ingredients"]) != inputs
                or not isinstance(row.get("results"), list) or len(row["results"]) != 1
                or type(row.get("keep_held_item", False)) is not bool
                or type(row.get("processing_time", 0)) is not int or not 0 <= row.get("processing_time", 0) <= 32767
                or row["type"] == "create_new_age:energising" and (
                    type(row.get("energy_needed", 0)) is not int or not 0 <= row.get("energy_needed", 0) <= 2**31 - 1)
                or row["type"] == "createaddition:charging" and any(
                    type(row.get(k)) is not int or not 0 <= row[k] <= 2**31 - 1 for k in ("energy", "max_charge_rate"))):
            raise ValueError("review assembly processor inputs, outputs or parameters")
        # Preserve full item selectors including alternatives/components. The associated native
        # processor is responsible for admitting these; a fluid selector has its own loader units.
        if row["type"] == "create:filling":
            row["ingredients"] = [row["ingredients"][0], convert_fluid(row["ingredients"][1], bucket=bucket)]
        row["results"] = [item_stack(row["results"][0])]
        sequence.append(row)
    return dict(fields, sequence=sequence)


def normalize(value):
    if not isinstance(value, dict) or not isinstance(value.get("type"), str) or value["type"] not in TYPES:
        raise ValueError("expected a pressing, cutting, deploying, polishing or item application recipe")
    machine = value["type"]
    fields = value.copy()
    if "category" in fields and fields.pop("category") != "misc":
        raise ValueError("review processing category")
    if machine == "create:cutting":
        if "processingTime" in fields:
            if "processing_time" in fields:
                raise ValueError("ambiguous processing time")
            fields["processing_time"] = fields.pop("processingTime")
        ticks = fields.get("processing_time", 0)
        if type(ticks) is not int or not 0 <= ticks <= 32767:
            raise ValueError("invalid saw processing time")
    if machine in HELD and "keepHeldItem" in fields:
        if "keep_held_item" in fields:
            raise ValueError("ambiguous tool retention")
        fields["keep_held_item"] = fields.pop("keepHeldItem")
    if type(fields.get("keep_held_item", False)) is not bool:
        raise ValueError("invalid tool retention")
    allowed = {"type", "ingredients", "results"}
    if machine in HELD:
        allowed.add("keep_held_item")
    if machine == "create:cutting":
        allowed.add("processing_time")
    if unknown := fields.keys() - allowed:
        raise ValueError(f"review processing field {min(unknown)!r}")
    inputs, outputs = fields.get("ingredients"), fields.get("results")
    if not isinstance(inputs, list) or len(inputs) != (2 if machine in HELD else 1):
        raise ValueError("unexpected number of processing ingredients")
    for source in inputs:
        if isinstance(source, str):
            item(source.removeprefix("#"))
        elif isinstance(source, dict) and source.keys() in ({"item"}, {"tag"}):
            item(next(iter(source.values())))
        else:
            raise ValueError("review processing ingredient")
    if not isinstance(outputs, list) or len(outputs) != 1:
        raise ValueError("expected one deterministic depot output")
    stack = convert_result(outputs[0])
    maximum = 1 if machine == "create:item_application" else stack_limits().get(stack["id"], 64)
    if "amount" in stack or stack.get("chance", 1) != 1 or stack.get("count", 1) > maximum:
        raise ValueError("expected one deterministic depot stack")
    return dict(fields, results=[stack])


def case_for(value, tags):
    recipe = normalize(value)
    output = recipe["results"][0]
    key = output["id"]
    inputs = recipe["ingredients"]
    source = ingredient(inputs[0], tags, avoid={key})
    if source == key:
        raise ValueError("indistinguishable depot input and output")
    case = dict(machine=recipe["type"], input=source, output=key, count=output.get("count", 1))
    if recipe["type"] == POLISH:
        case.update(tool="create:sand_paper", keep=True)
    if len(inputs) == 2:
        case.update(tool=ingredient(inputs[1], tags), keep=recipe.get("keep_held_item", False))
    if recipe["type"] == "create:cutting":
        if recipe.get("processing_time", 0) > 1000:
            raise ValueError("long processing time")
        case.update(ticks=recipe.get("processing_time", 0))
    return case


def stack(key, count=1):
    return f'{{id:"{key}",count:{count}}}'


def saw_cycles(cases, recipes):
    """Find the other recipes that a powered saw's output filter also admits."""
    counts = defaultdict(dict)
    for recipe in recipes:
        if recipe["type"] != "minecraft:stonecutting" or recipe["path"].endswith("_manual_only.json"):
            continue
        # The live probe supplies a separate concrete row for each local tag
        # member and alternative. Count one recipe only once across witnesses.
        source, = recipe["inputs"]
        counts[source, recipe["output"]][recipe["path"]] = recipe["count"]
    for case in cases:
        if case.get("machine") == "create:cutting":
            choices = counts.get((case["input"], case["output"]), {})
            if choices:
                case["stonecutting"] = dict(sorted(choices.items()))


def application_steps(cases, shared_state):
    """Apply the held ingredient in the world and check the destination state and hand."""
    suffix = ""
    if shared_state is not None:
        pairs = shared_state.split(",")
        if (not all(re.fullmatch(r"[a-z0-9_]+=[a-z0-9_]+", pair) for pair in pairs)
                or len({p.split("=")[0] for p in pairs}) != len(pairs)):
            raise ValueError("expected unique shared block properties")
        suffix = f"[{shared_state}]"
    for case in cases:
        yield "# " + case["path"]
        yield "cmd clear crafter"
        yield "bot hotbar 0"
        yield f'cmd setblock 4 152 4 {case["input"]}{suffix}'
        yield f'await-cmd 10 ^Test passed$ && execute if block 4 152 4 {case["input"]}{suffix}'
        yield f'cmd item replace entity crafter weapon.mainhand with {case["tool"]}'
        yield "await 5 Replaced a slot on crafter"
        yield "bot use 4 152 4 north"
        yield f'await-cmd 10 ^Test passed$ && execute if block 4 152 4 {case["output"]}{suffix}'
        if case["keep"]:
            yield f'await-cmd 5 ^Found 1 matching item && clear crafter {case["tool"]} 0'
        else:
            yield "await-cmd 5 ^Test passed$ && execute unless data entity crafter Inventory[{Slot:0b}]"
            yield f'await-cmd 5 No items were found on player crafter && clear crafter {case["tool"]} 0'


def depot_steps(cases):
    # Leave a full block between lanes and never run two jobs on one depot.
    positions = [(x, z) for z in (5, 8, 11, 14) for x in (2, 5, 8, 11, 14)]
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    for start in range(0, len(cases), len(positions)):
        batch = list(zip(positions, cases[start:start + len(positions)]))
        yield "cmd fill 0 151 0 15 157 15 minecraft:air"
        yield "cmd fill 0 151 0 15 151 15 minecraft:stone"
        yield from sprint(5)
        yield "cmd kill @e[type=minecraft:item,x=0,y=145,z=0,dx=15,dy=20,dz=15]"
        for (x, z), case in batch:
            if case["machine"] == "create:cutting":
                yield f"cmd setblock {x} 152 {z-1} create:depot"
                continue
            yield f"cmd setblock {x} 152 {z} create:depot"
            yield (f'cmd summon minecraft:item {x}.5 154 {z}.5 '
                   f'{{Item:{stack(case["input"])},PickupDelay:32767s,Motion:[0.0d,0.0d,0.0d]}}')
        yield from sprint(25)
        setup, tools, locks, filters, saws, checks = [], [], [], [], [], []
        for (x, z), case in batch:
            label = "# " + case["path"]
            yield label
            checks.append(label)
            saw = case["machine"] == "create:cutting"
            if saw:
                output = f"{x} 152 {z-1}"
                y = 152
                block = "mechanical_saw[axis_along_first=true,facing=up,flipped=false]"
                # Saw recipes share inputs with stonecutting. Select the release
                # output at the real filter slot before supplying any input.
                filters.extend([f"cmd tp crafter {x}.5 152 {z+1}.5 180 45",
                                rf"await 10 \[bot\] teleported to .*{x}\.5.*152\.0.*{z+1}\.5",
                                f'cmd item replace entity crafter hotbar.0 with {case["output"]}',
                                "await 5 Replaced a slot on crafter", "bot hotbar 0",
                                f"bot use {x} 152 {z} up main 0.6875 0.75 0.5",
                                rf'await 5 ^\[bot\] chat: .*Filter: {re.escape(case["output"])}$'])
                saws.append(f'cmd summon minecraft:item {x}.5 153.25 {z}.5 '
                            f'{{Item:{stack(case["input"])},PickupDelay:32767s,Motion:[0.0d,0.0d,0.0d]}}')
                # The saw increments its recipe index before cutting. With a
                # shared filter it visits stonecutting first, then wraps to
                # Create's recipe. Keep the saw in place between deliveries.
                for path, count in case.get("stonecutting", {}).items():
                    prior = stack(case["output"], count)
                    checks.extend([f"# {path}",
                                   f"cmd execute if data block {output} {{HeldItem:{{Item:{prior}}}}} "
                                   f"unless data block {output} OutputBuffer.Items[0]", "await 3 ^Test passed$",
                                   f"cmd setblock {output} minecraft:air", *sprint(5),
                                   f"cmd kill @e[type=minecraft:item,x={x},y=151,z={z-1},dx=0,dy=4,dz=0]",
                                   f"cmd setblock {output} create:depot", *sprint(5),
                                   f"cmd execute unless data block {output} HeldItem", "await 3 ^Test passed$",
                                   saws[-1], *sprint(180 + case["ticks"] // 5), label])
            else:
                output = f"{x} 152 {z}"
                y = 154
                yield f'cmd execute if data block {output} {{HeldItem:{{Item:{stack(case["input"])}}}}}'
                yield "await 3 ^Test passed$"
                block = ("deployer[axis_along_first=true,facing=down]" if "tool" in case
                         else "mechanical_press[facing=east]")
            yield f"cmd setblock {x} {y} {z} create:{block}"
            yield f"cmd setblock {x-1} {y} {z} create:creative_motor[facing=east]"
            setup.append(f"cmd kinetics {x-1} {y} {z} 128")
            if "tool" in case:
                # Hold the hand while the chute fills it. A retained axe could
                # otherwise strip several oxidation stages before we inspect it.
                lock = f"cmd setblock {x+1} 154 {z}"
                locks.append(lock)
                yield f"{lock} minecraft:redstone_block"
                tools.extend([f"cmd setblock {x} 155 {z} create:chute", f"cmd setblock {x} 156 {z} minecraft:chest",
                              f'cmd item replace block {x} 156 {z} container.0 with {case["tool"]} 1'])
                held = (f'if data block {x} 154 {z} {{Deployer:{{HeldItem:{stack(case["tool"])}}}}}'
                        if case["keep"] else f"unless data block {x} 154 {z} Deployer.HeldItem")
                checks.extend([f"cmd execute {held} unless data block {x} 156 {z} Items[0]", "await 3 ^Test passed$"])
                if case["machine"] == POLISH:
                    checks.extend([f'cmd data get block {x} 154 {z} Deployer.HeldItem.components."minecraft:damage"',
                                   "await 3 block data: 1$"])
            result = stack(case["output"], case["count"])
            checks.extend([f"cmd execute if data block {output} {{HeldItem:{{Item:{result}}}}} "
                           f"unless data block {output} OutputBuffer.Items[0]", "await 3 ^Test passed$"])
        yield from sprint(5)
        yield from setup
        if filters:
            yield from filters
            yield "cmd clear crafter"
            yield "cmd tp crafter 4.5 152 2.5 0 0"
            yield r"await 10 \[bot\] teleported to .*4\.5.*152\.0.*2\.5"
        if tools:
            yield from tools
            yield from sprint(40)
            for lock in locks:
                yield f"{lock} minecraft:air"
            # At 128 RPM the first stroke takes six ticks. Relock before
            # the hand finishes retracting so each lane performs one action.
            yield from sprint(8)
            for lock in locks:
                yield f"{lock} minecraft:redstone_block"
        yield from saws
        yield from sprint(180 + max(case.get("ticks", 0) for _, case in batch) // 5)
        yield from checks
    yield "cmd tick unfreeze"
