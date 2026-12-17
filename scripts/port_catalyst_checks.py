"""Survival probes for a non-consumed catalyst and in-place carrier result."""

from collections import Counter
import re


ID = r"[a-z0-9_.-]+:[a-z0-9_./-]+"
STATE = ID + r"(?:\[[a-z0-9_]+=[a-z0-9_]+(?:,[a-z0-9_]+=[a-z0-9_]+)*\])?"


def ident(value, pattern=ID):
    if (not isinstance(value, str) or len(value) > 256 or not re.fullmatch(pattern, value)
            or value.split("[")[0] in {"minecraft:air", "minecraft:void_air", "minecraft:cave_air"}):
        raise ValueError("expected a resource identifier or block state")
    return value


def stack(item, n, marker, repair, detail=None):
    """Return the saved stack, then its item-replace argument."""
    item = ident(item)
    if type(n) is not int or not 1 <= n <= 99:
        raise ValueError("expected a positive single-stack count")
    patch = {}
    if detail is not None and marker is None:
        raise ValueError("detail requires a marker")
    if marker is not None:
        if any(type(v) is not int or not -(2**31) <= v < 2**31
               for v in (marker, detail) if v is not None):
            raise ValueError("expected a signed marker or detail")
        suffix = f",Detail:{detail}" if detail is not None else ""
        patch["minecraft:custom_data"] = f"{{Marker:{marker}{suffix}}}"
    if repair is not None:
        if type(repair) is not int or not 1 <= repair < 2**31:
            raise ValueError("expected a non-default repair cost")
        patch["minecraft:repair_cost"] = str(repair)
    data = ",".join(f'"{k}":{v}' for k, v in patch.items())
    data = f",components:{{{data}}}" if patch else ""
    args = ",".join(f"{k}={v}" for k, v in patch.items())
    return f'{{id:"{item}",count:{n}{data}}}', f"{item}{'[' + args + ']' if patch else ''} {n}"


def observe(phase, index, checks):
    key = f"moddedmc:catalyst-{phase}-{index}"
    return (f"await-cmd 30 ^Storage {key} has the following contents: && execute "
            + " ".join(checks) + f" run data get storage {key}")


def catalyst_case(row, package_line, fixture_steps, datapack_steps, encode_steps):
    machine = row["machine"]
    spec = machine["catalyst"]
    if (set(row) != {"name", "mods", "machine", "prepare"} or set(machine) != {"catalyst"}
            or not isinstance(row["prepare"], str) or not row["prepare"].strip()
            or not isinstance(spec, dict) or set(spec) != {"carrier", "held", "buffer", "datapack", "stations"}):
        raise ValueError("expected one catalyst probe and local setup")
    carrier = ident(spec["carrier"])
    held, buffer = spec["held"], spec["buffer"]
    if (not all(isinstance(k, str) and re.fullmatch(r"[A-Za-z_]\w*(?:\.\w+)*", k, re.ASCII)
                for k in (held, buffer)) or held.split(".")[0] == buffer.split(".")[0]):
        raise ValueError("expected independent held stack and output list paths")
    stations = spec["stations"]
    if not isinstance(stations, list) or not 1 <= len(stations) <= 9:
        raise ValueError("expected one selected slot per station")
    cells, totals = set(), Counter()
    payouts = set()

    def cell(pos):
        if (not isinstance(pos, list) or len(pos) != 3
                or any(type(v) is not int or not -(2**31) <= v < 2**31 for v in pos)
                or tuple(pos) in cells):
            raise ValueError("expected independent carrier and catalyst cells")
        cells.add(tuple(pos))
        return " ".join(map(str, pos))

    pack, enable = datapack_steps(spec["datapack"])
    join = ["botstart tester", r"await 30 \[bot\] joined as tester"]
    steps = [package_line(row), pack, "start", *enable, *join, "cmd gamemode survival tester",
             fixture_steps("prepare", row["prepare"])]
    witnesses, collect, final = [], [], []
    for index, probe in enumerate(stations):
        if not isinstance(probe, dict):
            raise ValueError("expected a catalyst station")
        retained = probe.get("retain", False)
        optional = {"marker", "repair", "detail"}
        required = {"pos", "site", "block", "input", "count"}
        if retained:
            required.add("retain")
        else:
            required.update(("output", "per_input"))
            optional.add("result_marker")
        if type(retained) is not bool or set(probe) - optional != required:
            raise ValueError("expected a retained stack or an explicit result per input")
        pos, site = cell(probe["pos"]), cell(probe["site"])
        x, y, z = probe["pos"]
        block = ident(probe["block"], STATE)
        item, n = probe["input"], probe["count"]
        marker = probe.get("marker")
        before, command = stack(item, n, marker, probe.get("repair"), probe.get("detail"))
        after = before
        if not retained:
            if type(probe["per_input"]) is not int:
                raise ValueError("expected integer units per input")
            item, n = probe["output"], n * probe["per_input"]
            marker = probe.get("result_marker")
            after, _ = stack(item, n, marker, None)
            if item == probe["input"]:
                raise ValueError("an output must be distinct from its input")
        if (item, marker) in payouts or (item, None) in payouts or (marker is None and item in totals):
            raise ValueError("use distinct markers for same-item payouts")
        payouts.add((item, marker))
        totals[item] += n
        move = [f"cmd tp tester {x + .5} {y} {z + .5} 0 0", f"bot hotbar {index}"]
        selected = [f"if data entity tester {{SelectedItemSlot:{index}}}",
                    f"if entity @a[name=tester,x={x},y={y},z={z},distance=..3]"]
        fixed = [f"if block {pos} {carrier}", f"if block {site} {block}",
                 f"unless data block {pos} {buffer}[0]",
                 f"unless entity @e[type=minecraft:item,x={x},y={y},z={z},distance=..3]"]
        empty = "unless data entity tester Inventory[0]"
        slot = f"unless data entity tester Inventory[{{Slot:{index}b}}]"
        free = f"unless data block {pos} {held}"
        ready = [*fixed, *selected, free, "unless data entity tester Inventory[1]",
                 f"if data entity tester Inventory[{{Slot:{index}b,{before[1:]}]"]
        if "marker" not in probe:
            ready.append(f'unless data entity tester Inventory[{{Slot:{index}b}}].components."minecraft:custom_data"')
        if "repair" not in probe:
            ready.append(f'unless data entity tester Inventory[{{Slot:{index}b}}].components."minecraft:repair_cost"')
        steps += [*move, f"cmd item replace entity tester hotbar.{index} with {command}", observe("ready", index, ready),
                  f"bot use {pos}", observe("debit", index, [*fixed, empty, f"if data block {pos} {held}{before}"])]
        stored = [*fixed, f"if data block {pos} {held}{after}"]
        witnesses.append([*stored, empty])
        paid = [*fixed, free, f"if data entity tester Inventory[{after}]"]
        bounded = f"unless data entity tester Inventory[{len(stations)}]"
        collect += [*move, observe("select", index, [*selected, slot, *stored]), f"bot use {pos}",
                    observe("take", index, [*paid, f"unless data entity tester Inventory[{index + 1}]"])]
        final.append(observe("saved", index, [*paid, bounded]))
    if stations[-1].get("retain"):
        raise ValueError("put a working station last to bound the refusal window")
    # Observe the last conversion first: a refused stack must survive the
    # processing window, not simply be present immediately after insertion.
    for phase in ("done", "restored"):
        steps.extend(observe(phase, index, witnesses[index]) for index in reversed(range(len(stations))))
        if phase == "done":
            steps += ["cmd save-all flush", "await 30 Saved the game", "crash", "", "start", *join]
    counts = [f"await-cmd 20 Found {n} matching item && clear tester {item} 0" for item, n in totals.items()]
    steps += [*collect, *counts, "bot quit", "stop", "", "start", *join, *final, *counts, "bot quit", "stop",
              r"reject-log (?i)panicked|trapped|failed to register|\[bot\] error|That position is not loaded"]
    return {f"{row['name']}-catalyst.txt": encode_steps(steps)}
