"""Exercise a real held block click, distinct from the host's empty fallback."""

import re

import port_recovery as recovery
from port_jar import identifier


NAME = re.compile(r"[a-z][a-z0-9_-]{0,32}")
ITEM = r"[a-z0-9_.-]+:[a-z0-9_./-]+"
STATE = re.compile(ITEM + r"(?:\[[a-z0-9_]+=[a-z0-9_-]+(?:,[a-z0-9_]+=[a-z0-9_-]+)*\])?")
FIELD = re.compile(r"[a-zA-Z_][a-zA-Z0-9_]{0,31}")
FACES = {"down", "up", "north", "south", "west", "east"}


def fields(row):
    if (not isinstance(row, dict) or not 1 <= len(row) <= 8
            or not all(isinstance(key, str) and FIELD.fullmatch(key) for key in row)
            or len(row) != len({key.lower() for key in row})):
        raise ValueError("expected distinct simple block-entity fields")
    nbt = {}
    for key, value in row.items():
        if value == "absent":
            nbt[key] = None
        elif type(value) is bool:
            nbt[key] = f"{int(value)}b"
        elif type(value) is int and -(2**31) <= value < 2**31:
            nbt[key] = str(value)
        else:
            raise ValueError("expected an int, byte boolean, or absent field")
    return nbt


def guard(name, *checks):
    return (f"await-cmd 15 ^Storage moddedmc:{name} has the following contents: && execute "
            f"{' '.join(checks)} run data get storage moddedmc:{name}")


def guarded_use_cases(row):
    if (row.keys() != {"name", "mods", "seed", "prepare", "block_use_guard"}
            or type(row["seed"]) is not int or not -(2**63) <= row["seed"] < 2**63
            or not isinstance(row["prepare"], str) or not row["prepare"].strip()):
        raise ValueError("expected guarded block use, seed and local setup")
    packages = recovery.package_line(row)
    if not all(map(identifier, [row["name"], *row["mods"]])):
        raise ValueError("expected portable scenario and package names")
    cases = row["block_use_guard"]
    if not isinstance(cases, list) or not 1 <= len(cases) <= 8:
        raise ValueError("expected one to eight guarded clicks")
    steps = [f"# -Seed {row['seed']}: isolated guarded interaction.",
             packages, "start", recovery.fixture_steps("prepare", row["prepare"]),
             "botstart tester", r"await 30 \[bot\] joined as tester", "cmd gamemode survival tester"]
    seen, positions = set(), set()
    for case in cases:
        if (not isinstance(case, dict)
                or case.keys() - {"item"} != {"name", "target", "aim", "face", "slot", "state", "before", "after"}):
            raise ValueError("invalid guarded click")
        name, pos, aim, face, slot, state = (case[k] for k in ("name", "target", "aim", "face", "slot", "state"))
        if (not isinstance(name, str) or not NAME.fullmatch(name) or name in seen
                or not isinstance(pos, list) or len(pos) != 3
                or not all(type(n) is int and -30_000_000 <= n <= 30_000_000 for n in pos)
                or tuple(pos) in positions or not isinstance(aim, list) or len(aim) != 5
                or not all(type(n) in (int, float) and -30_000_000 <= n <= 30_000_000 for n in aim)
                or abs(aim[3]) > 180 or abs(aim[4]) > 90
                or sum((a - b) ** 2 for a, b in zip(aim[:3], pos)) > 16
                or not isinstance(face, str) or face not in FACES or type(slot) is not int or not 0 <= slot < 9
                or not isinstance(state, str) or len(state) > 512 or not STATE.fullmatch(state)):
            raise ValueError("expected distinct reachable cells, valid aim and a main-hand slot")
        seen.add(name)
        positions.add(tuple(pos))
        before, after = fields(case["before"]), fields(case["after"])
        if before.keys() != after.keys():
            raise ValueError("compare the same fields before and after")
        p = " ".join(map(str, pos))
        token = f"{row['name']}-{name}"
        steps += [f"# {name}: one use packet, then a server-side fence on the same connection.",
                  f"cmd tp tester {' '.join(map(str, aim))}",
                  rf"await 15 \[bot\] teleported to .*{re.escape(str(aim[0]))}.*{re.escape(str(aim[2]))}",
                  f"bot hotbar {slot}"]
        hand = f"unless data entity tester Inventory[{{Slot:{slot}b}}]"
        if "item" not in case:
            steps.append(f"cmd item replace entity tester hotbar.{slot} with minecraft:air")
        else:
            stack = case["item"]
            if not isinstance(stack, dict) or stack.keys() != {"id", "count", "marker"}:
                raise ValueError("expected one marked held stack or a genuinely empty hand")
            item, count, marker = (stack[k] for k in ("id", "count", "marker"))
            if (not isinstance(item, str) or len(item) > 256 or not re.fullmatch(ITEM, item) or item == "minecraft:air"
                    or type(count) is not int or not 1 <= count <= 64 or type(marker) is not int
                    or not -(2**31) <= marker < 2**31):
                raise ValueError("invalid held item, count or marker")
            steps.append(f"cmd item replace entity tester hotbar.{slot} with "
                         f"{item}[minecraft:custom_data={{Marker:{marker}}}] {count}")
            hand = (f'if data entity tester Inventory[{{Slot:{slot}b,id:"{item}",count:{count},'
                    f'components:{{"minecraft:custom_data":{{Marker:{marker}}}}}}}]')
        x, y, z = pos
        for phase, expected in (("before", before), ("after", after)):
            if phase == "after":
                ack = ("BLOCK_USE_" + token).upper().replace("-", "_")
                steps += [f"bot use {p} {face} main", f"bot cmd say {ack}",
                          f"await 15 executed command /say {ack}"]
            steps.append(guard(f"{token}-{phase}-hand",
                               f"if entity @a[name=tester,x={x},y={y},z={z},distance=..4]",
                               f"if data entity tester {{SelectedItemSlot:{slot}}}", hand))
            steps.append(guard(f"{token}-{phase}-state", f"if loaded {p}", f"if block {p} {state}"))
            for field, value in expected.items():
                check = (f"unless data block {p} {field}" if value is None
                         else f"if data block {p} {{{field}:{value}}}")
                steps.append(guard(f"{token}-{phase}-field-{field.lower()}", check))
    steps += ["bot quit", "stop", r"reject-log (?i)panicked|trapped|failed to register|\[bot\] error"]
    return {f"{row['name']}.txt": recovery.encode_steps(steps)}
