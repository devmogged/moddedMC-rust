"""Exercise release cooking times and outputs in actual ticking stations."""

from collections import defaultdict

# Vanilla defaults when the recipe omits cookingtime, in ticks.
STATIONS = {
    "minecraft:smelting": ("furnace", 200),
    "minecraft:blasting": ("blast_furnace", 100),
    "minecraft:smoking": ("smoker", 100),
    "minecraft:campfire_cooking": ("campfire", 600),
}


def station(value):
    kind = value.get("type") if isinstance(value, dict) else None
    if not isinstance(kind, str) or kind not in STATIONS:
        raise ValueError("choose a furnace, blast furnace, smoker or campfire recipe")
    block, default = STATIONS[kind]
    ticks = value.get("cookingtime", default)
    if type(ticks) is not int or not 1 <= ticks <= 32767:
        raise ValueError("expected a positive cooking time that fits a saved furnace")
    if "count" in value:
        raise ValueError("unexpected top-level cooking count")
    return block, ticks


def sprint(ticks):
    yield f"cmd tick sprint {ticks}t"
    yield rf"await {max(90, ticks // 10 + 10)} commands\.tick\.sprint\.report"


def cooking_steps(cases, polymorph=False):
    # Keep a whole batch in the same loaded chunk. Leave room between fires
    # so a neighboring drop cannot satisfy a check for the same result.
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    yield "cmd fill 0 151 0 15 151 15 minecraft:stone"
    groups = defaultdict(list)
    for case in cases:
        groups[case["ticks"]].append(case)
    positions = [(x, z) for z in range(3, 16, 3) for x in range(3, 16, 3)]
    if polymorph:
        # Use one station within reach. A player can have only one live menu.
        positions = [(4, 3)]
        yield "cmd item replace entity crafter hotbar.8 with minecraft:barrier"
    for ticks, group in sorted(groups.items()):
        for start in range(0, len(group), len(positions)):
            yield ""
            yield "cmd fill 0 152 0 15 155 15 minecraft:air"
            yield "cmd kill @e[type=minecraft:item,x=0,y=151,z=0,dx=15,dy=4,dz=15]"
            before, after = [], []
            for (x, z), case in zip(positions, group[start:start + len(positions)]):
                pos = f"{x} 152 {z}"
                campfire = case["station"] == "campfire"
                block = "minecraft:" + case["station"] + ("[lit=true]" if campfire else "")
                source = f'{{Slot:0b,id:"{case["input"]}",count:1}}'
                # Five blocks cover even 32767 ticks at a smoker's double fuel rate.
                fuel = "" if campfire else ',{Slot:1b,id:"minecraft:coal_block",count:5}'
                yield f'cmd setblock {pos} {block}{{Items:[{source}{fuel}]}}'
                if polymorph:
                    yield (f"await-cmd 10 ^Test passed && execute if block {pos} {block} "
                           f"if data block {pos} {{Items:[{source}]}}")
                    yield f"bot use {pos} north"
                    yield "bot expect inventory-within 10 slot 38 minecraft:barrier 1"
                    yield f'bot menu-cmd polymorph transfer {{menu}} "{case["recipe"]}"'
                    yield (f'await-cmd 10 ^Test passed$ && execute if data block {pos} '
                           f'{{"moddedmc:cooking_recipe":"{case["recipe"]}",Items:[{source}]}}')
                    yield "bot inventory-close"
                    yield r"await 10 \[bot\] did: inventory-close"

                progress = ""
                if ticks > 1:
                    progress = (f"CookingTimes:[I;{ticks-1},0,0,0],CookingTotalTimes:[I;{ticks},0,0,0],"
                                if campfire else f"cooking_time_spent:{ticks-1}s,cooking_total_time:{ticks}s,")
                name = f'# {case["path"]}'
                # The sprint report can arrive before the console observes the final tick.
                # Repeat only the read while time is frozen at this exact boundary.
                before.extend([name, f"await-cmd 3 ^Test passed$ && execute if data block {pos} {{{progress}Items:[{source}]}}"
                               f" unless data block {pos} Items[{{Slot:2b}}]"])
                stack = f'id:"{case["output"]}",count:{case["count"]}'
                if campfire:
                    after.extend([name, r"await-cmd 3 ^Test passed\. Count: 1$ && "
                                  f"execute unless data block {pos} Items[0] if entity "
                                  f"@e[type=minecraft:item,x={x}.5,y=153,z={z}.5,distance=..1,"
                                  f"nbt={{Item:{{{stack}}}}}]"])
                else:
                    result = f'Items:[{{Slot:2b,{stack}}}],RecipesUsed:{{"{case["recipe"]}":1}}'
                    after.extend([name, f"await-cmd 3 ^Test passed$ && execute if data block {pos} {{{result}}}"
                                  f" unless data block {pos} Items[{{Slot:0b}}]"])
            if ticks > 1:
                yield from sprint(ticks - 1)
            yield from before
            yield from sprint(1)
            yield from after
    yield "cmd tick unfreeze"
