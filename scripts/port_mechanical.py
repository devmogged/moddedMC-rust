"""Import Create mechanical crafting patterns and test them on powered grids."""

from collections import Counter

from port_cooking import sprint
from port_crafting import ingredient, item, simple_result
from port_processing import stack_limits

TYPE = "create:mechanical_crafting"
MAX_SIDE = 9


def normalize(value):
    if not isinstance(value, dict) or value.get("type") != TYPE:
        raise ValueError("expected a mechanical crafting recipe")
    recipe = value.copy()
    if "acceptMirrored" in recipe:
        if "accept_mirrored" in recipe:
            raise ValueError("ambiguous mechanical crafting mirror flag")
        recipe["accept_mirrored"] = recipe.pop("acceptMirrored")
    if type(recipe.get("accept_mirrored")) is not bool:
        raise ValueError("expected a mechanical crafting mirror flag")
    if (recipe.keys() - {"type", "key", "pattern", "result", "category", "accept_mirrored", "show_notification"}
            or recipe.get("category", "misc") != "misc" or type(recipe.get("show_notification", True)) is not bool):
        raise ValueError("review mechanical crafting fields")
    rows, keys = recipe.get("pattern"), recipe.get("key")
    if (not isinstance(keys, dict) or not keys or " " in keys or not isinstance(rows, list)
            or not 1 <= len(rows) <= MAX_SIDE
            or not all(isinstance(row, str) and 1 <= len(row) <= MAX_SIDE for row in rows)
            or len({len(row) for row in rows}) != 1 or set("".join(rows)) - {" "} != keys.keys()):
        raise ValueError("invalid mechanical crafting pattern")
    for definition in keys.values():
        choices = definition if isinstance(definition, list) else [definition]
        if not 1 <= len(choices) <= 128:
            raise ValueError("invalid mechanical crafting alternatives")
        for choice in choices:
            if isinstance(choice, str):
                item(choice.removeprefix("#"))
            elif isinstance(choice, dict) and choice.keys() in ({"item"}, {"tag"}):
                item(next(iter(choice.values())))
            else:
                raise ValueError("review mechanical crafting ingredient")
    output, count = simple_result(recipe)
    if count > stack_limits().get(output, 64):
        raise ValueError("oversized mechanical crafting output")
    if "item" in recipe["result"]:
        recipe["result"] = dict(recipe["result"])
        recipe["result"]["id"] = recipe["result"].pop("item")
    return recipe


def case_for(value, tags):
    recipe = normalize(value)
    output, count = simple_result(recipe)
    examples = {symbol: ingredient(key, tags) for symbol, key in recipe["key"].items()}
    # Like the native matcher, trim blank borders but preserve internal gaps.
    rows = recipe["pattern"]
    occupied = [(y, x) for y, row in enumerate(rows) for x, symbol in enumerate(row) if symbol != " "]
    ys, xs = zip(*occupied)
    grid = [[examples.get(symbol) for symbol in line[min(xs):max(xs)+1]]
            for line in rows[min(ys):max(ys)+1]]
    items = Counter(key for row in grid for key in row if key)
    return dict(machine=TYPE, grid=grid, items=items, output=output, count=count,
                accept_mirrored=recipe["accept_mirrored"])


def orientations(case):
    grid = tuple(tuple(row) for row in case["grid"])
    yield grid
    mirror = tuple(row[::-1] for row in grid)
    if case["accept_mirrored"] and mirror != grid:
        yield mirror


def mechanical_steps(cases):
    # Each grid faces north. Its right-hand column is at the lowest world X.
    # Alternate the hopper side by height so a hopper never steals the row
    # above it. A redstone edge starts the whole grid, including empty cells.
    jobs = [(case, grid) for case in cases for grid in orientations(case)]
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    lanes = (5, 9, 13)
    for start in range(0, len(jobs), len(lanes)):
        yield "cmd fill 0 151 4 15 163 15 minecraft:air"
        yield from sprint(4)
        yield "cmd kill @e[type=minecraft:item,x=0,y=145,z=4,dx=15,dy=22,dz=11]"
        feed, power, checks = [], [], []
        for z, (case, grid) in zip(lanes, jobs[start:start + len(lanes)]):
            yield "# " + case["path"]
            height, width = len(grid), len(grid[0])
            center = 8
            left = center + width // 2
            drive = left - width
            yield f"cmd setblock {center} 151 {z} minecraft:barrel"
            for row, line in enumerate(grid):
                y = 151 + height - row
                for column, material in enumerate(line):
                    x = left - column
                    arrow = "down" if x == center else "left" if x < center else "right"
                    yield f"cmd setblock {x} {y} {z} create:mechanical_crafter[facing=north,pointing={arrow}]"
                    if material:
                        layer, side = (z + 1, "north") if y % 2 == 0 else (z - 1, "south")
                        feed.append(f"cmd setblock {x} {y} {layer} minecraft:hopper[facing={side}]")
                        feed.append(f"cmd item replace block {x} {y} {layer} container.0 with {material} 1")
            power.extend([f"cmd setblock {drive} 152 {z} create:cogwheel[axis=z,waterlogged=false]",
                          f"cmd setblock {drive} 152 {z+1} create:creative_motor[facing=north]"])
            barrel = f"{center} 151 {z}"
            checks.extend(["# " + case["path"],
                           f'cmd execute if data block {barrel} {{Items:[{{Slot:0b,id:"{case["output"]}",count:{case["count"]}}}]}}',
                           "await 3 ^Test passed$"])
        yield from sprint(4)
        yield from feed
        yield from sprint(18)
        yield from power
        yield from sprint(5)
        for z, (_, grid) in zip(lanes, jobs[start:start + len(lanes)]):
            yield f"cmd kinetics {8 + len(grid[0]) // 2 - len(grid[0])} 152 {z+1} 128"
            yield f"cmd setblock 8 152 {z-1} minecraft:redstone_block"
        yield from sprint(170)
        yield from checks
    yield "cmd tick unfreeze"
