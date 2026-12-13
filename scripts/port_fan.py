"""Exercise Create haunting and splashing on real depots."""

from port_cooking import sprint

CATALYSTS = {"create:haunting": "minecraft:soul_campfire[lit=true]",
             "create:splashing": "minecraft:oak_fence[waterlogged=true]"}


def fan_steps(cases):
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    yield "cmd scoreboard objectives add port_fan dummy"
    positions = [(x, z) for z in (4, 7, 10, 13) for x in (0, 8)]
    # Keep each catalyst in its own batch so water cannot extinguish a neighboring campfire.
    for kind, catalyst in CATALYSTS.items():
        machines = [(i, case, n) for i, case in enumerate(cases) if case["machine"] == kind for n in case["stacks"]]
        for start in range(0, len(machines), len(positions)):
            yield ""
            yield "cmd fill 0 151 0 15 158 15 minecraft:air"
            yield "cmd fill 0 151 0 15 151 15 minecraft:stone"
            yield from sprint(5)
            yield "cmd kill @e[type=minecraft:item,x=0,y=145,z=0,dx=15,dy=20,dz=15]"
            setup, checks = [], []
            duration = 0
            for slot, ((x, z), (index, case, n)) in enumerate(zip(positions, machines[start:start + len(positions)])):
                pos = f"{x+4} 152 {z}"
                source = case["input"]
                stack = f'{{id:"{source}",count:{n}}}'
                yield f"cmd setblock {pos} create:depot"
                yield f"cmd setblock {x+5} 153 {z} minecraft:stone"
                yield f"cmd summon minecraft:item {x+4}.5 154 {z}.5 {{Item:{stack},PickupDelay:32767s}}"
                setup.extend([
                    f'# {case["path"]}', f"cmd execute if data block {pos} {{HeldItem:{{Item:{stack}}}}}",
                    "await 3 ^Test passed$",
                    f"cmd setblock {x} 153 {z} create:creative_motor[facing=east]",
                    f"cmd setblock {x+1} 153 {z} create:encased_fan[facing=east]",
                    f"cmd setblock {x+2} 153 {z} {catalyst}",
                ])
                # FanProcessing takes 150 ticks per group of up to 16 items.
                duration = max(duration, 150 * ((n + 15) // 16))
                checks.extend([f'# {case["path"]}',
                               f'cmd execute unless data block {pos} {{HeldItem:{{Item:{{id:"{source}"}}}}}}',
                               "await 3 ^Test passed$"])
                for result, product in enumerate(case["products"]):
                    fixed = product["min"] > 0
                    hits = f"#fixed{index}_{start+slot}_{result}" if fixed else f"#hit{index}_{result}"
                    match = f'id:"{product["id"]}"'
                    if fixed:
                        match += f',count:{product["min"] * n}'
                    # If the first output misses its roll, the second occupies the held slot.
                    for path in (f"{{HeldItem:{{Item:{{{match}}}}}}}", f"OutputBuffer.Items[{{{match}}}]"):
                        checks.append(f"cmd execute if data block {pos} {path} run scoreboard players add {hits} port_fan 1")
                    if fixed:
                        checks.extend([f"cmd execute if score {hits} port_fan matches 1", "await 3 ^Test passed$"])
            yield from sprint(25)
            yield from setup
            yield from sprint(duration + 30)
            yield from checks
    for index, case in enumerate(cases):
        for slot, product in enumerate(case["products"]):
            if not product["min"]:
                yield f'# {case["path"]} {product["id"]}'
                yield f"cmd execute if score #hit{index}_{slot} port_fan matches 1.."
                yield "await 3 ^Test passed$"
    yield "cmd tick unfreeze"
