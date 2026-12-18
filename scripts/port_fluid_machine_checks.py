"""Checkpoint a fluid-fed block recipe without inventing commit hooks."""

import re


def block_recipe_checkpoint(row, checkpoint_case):
    """One recipe, several independent machines and their loaded work cells."""
    machine = row["machine"]
    if (set(row) != {"name", "mods", "prepare", "machine"}
            or not isinstance(row["prepare"], str) or not row["prepare"].strip()
            or set(machine) != {"fluid_recipe", "checkpoint"}):
        raise ValueError("expected a fluid block recipe and one checkpoint")
    recipe, checkpoint = machine["fluid_recipe"], machine["checkpoint"]
    if (not isinstance(recipe, dict)
            or set(recipe) - {"drop"} != {"owner", "tank", "clock", "input", "output", "fluid",
                              "capacity", "cost", "stations"}
            or not isinstance(checkpoint, dict)
            or set(checkpoint) - {"datapack"} != {"ticks", "intermediate", "idle"}):
        raise ValueError("missing recipe, tank or checkpoint settings")

    def identifier(value):
        if (not isinstance(value, str) or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", value)
                or value in ("minecraft:air", "minecraft:void_air", "minecraft:cave_air", "minecraft:empty")):
            raise ValueError("expected a nonempty resource id")
        return value

    def block_state(value):
        if not isinstance(value, str) or len(value) > 256:
            raise ValueError("expected a bounded block selector")
        base, sep, fields = value.partition("[")
        identifier(base)
        if sep:
            if not re.fullmatch(r"[a-z0-9_]+=[a-z0-9_]+(?:,[a-z0-9_]+=[a-z0-9_]+)*\]", fields):
                raise ValueError("expected literal block state properties")
            keys = [field.split("=")[0] for field in fields[:-1].split(",")]
            if len(set(keys)) != len(keys):
                raise ValueError("duplicate block state property")
        return value, base

    owner, source, product, fluid = (identifier(recipe[k]) for k in ("owner", "input", "output", "fluid"))
    capacity, cost = recipe["capacity"], recipe["cost"]
    partial, idle = checkpoint["intermediate"], checkpoint["idle"]
    tank, clock = recipe["tank"], recipe["clock"]
    if (source == product or type(cost) is not int or type(capacity) is not int
            or not 0 < cost <= capacity <= 2**31 - 1
            or any(type(v) is not int or not -(2**31) <= v < 2**31 for v in (partial, idle))
            or partial == idle):
        raise ValueError("expected a real conversion, valid costs and distinct progress")
    if (not isinstance(tank, str) or len(tank) > 256
            or not re.fullmatch(r"\w+(?:\[\d+\])*(?:\.\w+(?:\[\d+\])*)*", tank, re.ASCII)
            or not isinstance(clock, str) or not re.fullmatch(r"\w{1,64}", clock, re.ASCII)
            or re.split(r"[.\[]", tank, maxsplit=1)[0] == clock):
        raise ValueError("expected a separate tank path and scalar timer")
    stations = recipe["stations"]
    if not isinstance(stations, list) or not 1 <= len(stations) <= 8:
        raise ValueError("expected one to eight stations")
    byproduct = None
    if "drop" in recipe:
        drop = recipe["drop"]
        if (not isinstance(drop, dict) or set(drop) != {"item", "count", "marker"}
                or type(drop["count"]) is not int or not 1 <= drop["count"] <= 99
                or type(drop["marker"]) is not int or not -(2**31) <= drop["marker"] < 2**31):
            raise ValueError("expected one counted byproduct with a signed component marker")
        item = identifier(drop["item"])
        byproduct = ('{Item:{id:"%s",count:%d,components:{"minecraft:custom_data":{Marker:%d}}}}'
                     % (item, drop["count"], drop["marker"]))
    loaded = {}

    def position(pos):
        if (not isinstance(pos, list) or len(pos) != 3
                or any(type(n) is not int or not -(2**31) <= n < 2**31 for n in pos)
                or tuple(pos) in loaded):
            raise ValueError("expected distinct machine and work cells")
        loaded[tuple(pos)] = " ".join(map(str, pos))
        return loaded[tuple(pos)]

    labels = ("ready", "partial", "restored", "done", "reloaded")
    checks = {label: [] for label in labels}
    productive = 0
    targets = []
    for index, station in enumerate(stations):
        if not isinstance(station, dict) or station.keys() - {"fluid", "block", "result"} != {"pos", "target", "amount"}:
            raise ValueError("expected a tank position, target and amount")
        pos, target = position(station["pos"]), position(station["target"])
        block, base = block_state(station.get("block", source))
        liquid = identifier(station.get("fluid", fluid))
        amount = station["amount"]
        if type(amount) is not int or not 1 <= amount <= capacity:
            raise ValueError("expected a positive in-capacity fill")
        runs = base == source and liquid == fluid and amount >= cost
        result, result_id = block_state(station.get("result", product))
        if "result" in station and (not runs or result_id != product):
            raise ValueError("expected a result state on a productive station")
        productive += int(runs)
        if byproduct:
            if any(sum((x - y) ** 2 for x, y in zip(station["target"], other)) <= 36 for other in targets):
                raise ValueError("byproduct observation areas must not overlap")
            targets.append(station["target"])
        for label in labels:
            finished = runs and label in ("done", "reloaded")
            left = amount - cost if finished else amount
            marker = f"moddedmc:fluid-{label}-{index}"
            tests = [f"if block {pos} {owner}", f"if block {target} {result if finished else block}"]
            if left:
                tests.append(f'if data block {pos} {tank}{{id:"{liquid}",amount:{left}}}')
            else:
                tests.append(f"unless data block {pos} {tank}")
            if label != "ready":
                ticks = partial if runs and not finished else idle
                tests.append(f"if data block {pos} {{{clock}:{ticks}}}")
            x, y, z = station["target"]
            if finished and byproduct:
                tests.append(f"if entity @e[type=minecraft:item,x={x},y={y},z={z},distance=..3,nbt={byproduct}]")
            else:
                tests.append(f"unless entity @e[type=minecraft:item,x={x},y={y},z={z},distance=..2]")
            tests.append(f"run data get storage {marker}")
            checks[label].append(f"await-cmd 20 ^Storage {marker} has the following contents: && execute "
                                 + " ".join(tests))
    if not productive:
        raise ValueError("expected at least one recipe that can run")
    if byproduct:
        # Do not count natural drops elsewhere in a loaded chunk. Reject any
        # stray stack near the work cells and count all marked drops globally;
        # each active cell already has a separate, non-overlapping witness.
        bounds = [(min(axis) - 3, max(axis) - min(axis) + 6) for axis in zip(*targets)]
        area = ",".join(f"{axis}={start},d{axis}={span}" for axis, (start, span) in zip("xyz", bounds))
        marked = '{Item:{components:{"minecraft:custom_data":{Marker:%d}}}}' % drop["marker"]
        for label in ("done", "reloaded"):
            marker = f"moddedmc:byproduct-{label}"
            checks[label].append(f"await-cmd 20 ^Storage {marker} has the following contents: && execute "
                                 f"unless entity @e[type=minecraft:item,{area},nbt=!{byproduct}] "
                                 f"run data get storage {marker}")
            checks[label].append(rf"await-cmd 20 ^Test passed\. Count: {productive}$ && "
                                 f"execute if entity @e[type=minecraft:item,nbt={marked}]")
    load = "await-cmd 30 ^Test passed$ && execute " + " ".join(f"if loaded {p}" for p in loaded.values())
    return checkpoint_case(row, load, *("\n".join(checks[label]) for label in labels))
