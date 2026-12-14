"""Generate checks for powered millstones and crushing wheels."""

import math

from port_cooking import sprint
from port_processing import roll_counts

POSITIONS = [(x, z) for z in (4, 7, 10, 13) for x in (2, 7, 12)]


def result_steps(pos, inventory, products, count, index):
    for slot, product in enumerate(products):
        key = product["id"]
        low, high = product["min"] * count, product["max"] * count
        if "bonuses" in product:
            outcomes = roll_counts(product["bonuses"], count)
            if outcomes is None:
                raise ValueError("ambiguous grinding sample")
            if low:
                counts = "|".join(str(low + n) for n in sorted(outcomes))
                yield f'cmd data get block {pos} {inventory}[{{id:"{key}"}}].count'
                yield f"await 3 block data: ({counts})$"
            for extra, flags in sorted(outcomes.items()):
                for branch in range(len(product["bonuses"])):
                    if flags & (1 << branch):
                        yield (f'cmd execute if data block {pos} {inventory}[{{id:"{key}",count:{low + extra}}}] '
                               f"run scoreboard players add #hit{index}_{slot}_{branch} port_hits 1")
            continue
        if low == high:
            yield f'cmd execute if data block {pos} {inventory}[{{id:"{key}",count:{low}}}]'
            yield "await 3 ^Test passed$"
            continue
        # Some recipes roll a bonus of the same item as their guaranteed result.
        # Only a count above the guaranteed amount proves that bonus was observed.
        path = f'{inventory}[{{id:"{key}"}}]'
        hits = f"#hit{index}_{slot} port_hits"
        if low:
            counts = "|".join(str(n) for n in range(low, high + 1))
            yield f"cmd data get block {pos} {path}.count"
            yield f"await 3 block data: ({counts})$"
            yield (f'cmd execute if data block {pos} {path} unless data block {pos} {inventory}[{{id:"{key}",count:{low}}}] '
                   f"run scoreboard players add {hits} 1")
        else:
            yield f"cmd execute if data block {pos} {path} run scoreboard players add {hits} 1"


def grinding_steps(cases):
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    yield "cmd scoreboard objectives add port_hits dummy"
    machines = [(i, case, n) for i, case in enumerate(cases) for n in case["stacks"]]
    for start in range(0, len(machines), len(POSITIONS)):
        yield ""
        yield "cmd fill 0 151 0 15 158 15 minecraft:air"
        yield "cmd fill 3 151 1 5 151 4 minecraft:stone"
        # Removed controllers eject their old stacks upwards on the next tick.
        yield from sprint(5)
        yield "cmd kill @e[type=minecraft:item,x=0,y=145,z=0,dx=15,dy=20,dz=15]"
        batch = list(zip(POSITIONS, machines[start:start + len(POSITIONS)]))
        # Fill depots before their controllers exist. A real item landing on a
        # depot updates the live kinetic network as well as the saved data.
        crushers = [(x, z) for (x, z), (_, case, _) in batch if case["machine"] == "create:crushing"]
        for x, z in crushers:
            yield f"cmd setblock {x} 152 {z} create:depot"
            yield (f'cmd summon minecraft:item {x}.5 154 {z}.5 '
                   '{Item:{id:"minecraft:barrier",count:64},PickupDelay:32767s}')
        if crushers:
            yield from sprint(25)
        setup, inputs, enable, checks = [], [], [], []
        duration = 0
        for (x, z), (index, case, count) in batch:
            label = f'# {case["path"]}'
            yield label
            checks.append(label)
            stack = f'{{id:"{case["input"]}",count:{count}}}'
            if case["machine"] == "create:milling":
                pos, motor = f"{x} 152 {z}", f"{x} 151 {z}"
                yield f"cmd setblock {pos} create:millstone"
                yield f"cmd setblock {motor} create:creative_motor[facing=up]"
                setup.append(f"cmd kinetics {motor} 0")
                height, inventory = 154, "OutputInventory.Items"
                enable += [f"cmd execute if data block {pos} InputInventory.Items[{stack}]",
                           "await 3 ^Test passed$", f"cmd kinetics {motor} 256"]
                duration = max(duration, count * (1 + math.ceil(case["ticks"] / 16)))
                checks.append(f"cmd execute unless data block {pos} InputInventory.Items[0]")
            else:
                pos, below = f"{x} 153 {z}", f"{x} 152 {z}"
                for wheel, speed in ((x - 1, -128), (x + 1, 128)):
                    motor = f"{wheel} 153 {z-1}"
                    yield f"cmd setblock {wheel} 153 {z} create:crushing_wheel[axis=z]"
                    yield f"cmd setblock {motor} create:creative_motor[facing=south]"
                    setup.append(f"cmd kinetics {motor} {speed}")
                height, inventory = 155, "Inventory.Items"
                inputs += [f"cmd execute if block {pos} create:crushing_wheel_controller[facing=down,valid=true] "
                           f"unless data block {pos} Inventory.Items[0] "
                           f'if data block {below} {{HeldItem:{{Item:{{id:"minecraft:barrier",count:64}}}}}}',
                           "await 3 ^Test passed$"]
                duration = max(duration, case["ticks"])
                checks.append(f"cmd execute if data block {pos} {{Inventory:{{AppliedRecipe:1b}}}} "
                              f"unless data block {pos} Inventory.Items[{{Slot:0}}]")
            inputs.append(f"cmd summon minecraft:item {x}.5 {height} {z}.5 {{Item:{stack},PickupDelay:32767s}}")
            checks.append("await 3 ^Test passed$")
            checks.extend(result_steps(pos, inventory, case["products"], count, index))
        yield from sprint(5)
        yield from setup
        yield from sprint(5)
        yield from inputs
        yield from sprint(25)
        yield from enable
        yield from sprint(duration + 30)
        yield from checks
    for index, case in enumerate(cases):
        for slot, product in enumerate(case["products"]):
            if product["min"] == product["max"]:
                continue
            branches = [f"_{i}" for i in range(len(product.get("bonuses", ())))] or [""]
            for branch in branches:
                yield f'# {case["path"]} {product["id"]}'
                yield f"cmd execute if score #hit{index}_{slot}{branch} port_hits matches 1.."
                yield "await 3 ^Test passed$"
    yield "cmd tick unfreeze"
