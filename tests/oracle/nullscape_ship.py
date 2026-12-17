"""Native Nullscape crashed-ship regression; no Java or generated assets required.

Stage with nullscape_terrain.py stage; run nullscape-ship.txt on a fresh
Anvil/ZLib server, -Seed 12345 -Keep. Then, with the server stopped:
    python tests/oracle/nullscape_ship.py <native-run>

The release and the seed determine candidate X/Z, hull, rotation and child
draws. They do NOT establish biome eligibility or terrain height. One actual
native start and its Y=48 are fixed regression inputs. The other four are
no-ship controls in this build, not independent proof of Java absence.
"""
import argparse
import gzip
from itertools import product
import json
from pathlib import Path

import nullscape_saved as saved
import nullscape_seed as seed
import nullscape_terrain as terrain

SHIP = "nullscape:crashed_ship"
SITES = {"east": (160, 10), "nose": (161, 56), "southwest": (-143, -143),
         "far": (211, -87), "north": (110, -39)}
Y_ANCHOR = 48
CARDINAL = {"north": "east", "east": "south", "south": "west", "west": "north"}


def clockwise(entry):
    name, fields = saved.state(entry)
    result = {}
    for key, value in fields:
        if key == "axis":
            value = {"x": "z", "z": "x"}.get(value, value)
        if key == "facing":
            value = CARDINAL.get(value, value)
        result[CARDINAL.get(key, key)] = value
    return name, tuple(sorted(result.items()))


def shuffled(values, rng):
    items = list(values)
    for i in range(len(items) - 1, 0, -1):
        j = rng.bounded(i + 1)
        items[i], items[j] = items[j], items[i]
    return items


def template(pack, location):
    path = "data/nullscape/structure/" + location.removeprefix("nullscape:") + ".nbt"
    return saved.compound(gzip.decompress(pack[path]))


def site(pack, coords):
    cx, cz = coords
    placement = json.loads(pack["data/nullscape/worldgen/structure_set/crashed_ship.json"])["placement"]
    grid = placement["spacing"]
    if seed.candidate(placement, cx // grid, cz // grid) != coords:
        raise ValueError(f"{coords}: not a random-spread candidate")
    rng = seed.feature_random(cx, cz)
    turn = rng.bounded(4)
    hull = template(pack, seed.element(pack, "crashed_ship", rng)["location"])
    w, _, d = hull["size"]
    x, z = 16 * cx, 16 * cz
    dx, dz = [(w - 1, d - 1), (1 - d, w - 1), (1 - w, 1 - d), (d - 1, 1 - w)][turn]
    area = min(x, x + dx), min(z, z + dz), max(x, x + dx), max(z, z + dz)
    return area, hull, turn, rng


def predict(pack, hull, turn, rng):
    """Replay the two interior rollable sockets of the clockwise-rotated wreck."""
    if turn != 1 or hull["size"] != [18, 24, 28] or len(hull["blocks"]) != 1770:
        raise ValueError("unexpected far hull or rotation")
    cx, cz = SITES["far"]
    expected = {}
    sockets = []
    for block in hull["blocks"]:
        x, y, z = block["pos"]
        pos = (16 * cx - z, Y_ANCHOR + y, 16 * cz + x)
        state = clockwise(hull["palette"][block["state"]])
        if state[0] == "minecraft:jigsaw":
            jigsaw = block["nbt"]
            sockets.append((pos, jigsaw["pool"]))
            state = saved.state(jigsaw["final_state"])
        expected[pos] = state

    children = {}
    boxes = []
    for (x, y, z), pool in shuffled(sockets, rng):
        key = pool.removeprefix(SHIP + "/")
        source = json.loads(pack[f"data/nullscape/worldgen/template_pool/crashed_ship/{key}.json"])
        choices = [item["element"]["location"] for item in source["elements"] for _ in range(item["weight"])]
        piece = template(pack, shuffled(choices, rng)[0])
        rotation = shuffled(range(4), rng)[0]
        # Both selected children are 1x2x1 with one upward, rollable joint.
        if piece["size"] != [1, 2, 1] or sorted(b["pos"] for b in piece["blocks"]) != [[0, 0, 0], [0, 1, 0]]:
            raise ValueError("unexpected loot piece")
        base = (x, y - 2, z)
        boxes.extend((*base, x, y - 1, z))
        bottom = next(b for b in piece["blocks"] if b["pos"][1] == 0)
        expected[base] = saved.state(piece["palette"][bottom["state"]])
        expected[x, y - 1, z] = ("minecraft:air", ())
        children[key] = base, piece, bottom, rotation
    if len(expected) != 1770 or children.keys() != {"elytra", "brewing_stand"}:
        raise ValueError("missing hull blocks or child sockets")
    return expected, tuple(boxes), children


def check_loot(children, stands, frames):
    pos, _, bottom, _ = children["brewing_stand"]
    if len(stands) != 1 or tuple(stands[0][k] for k in "xyz") != pos:
        raise ValueError("missing, duplicate or misplaced brewing stand")
    for key in ("id", "BrewTime", "Fuel", "Items"):
        if stands[0].get(key) != bottom["nbt"][key]:
            raise ValueError(f"incorrect brewing stand {key}")

    pos, piece, _, rotation = children["elytra"]
    if len(frames) != 1 or len(piece["entities"]) != 1:
        raise ValueError("missing or duplicate frame")
    frame = frames[0]
    entry = piece["entities"][0]
    # The placement-relative position matters, not the template's old world Pos.
    if frame["Pos"] != [a + b for a, b in zip(pos, entry["pos"], strict=True)]:
        raise ValueError("misplaced frame")
    original = entry["nbt"]
    for key in ("id", "Facing", "ItemRotation", "Item", "Invisible", "Fixed", "ItemDropChance"):
        if frame.get(key) != original[key]:
            raise ValueError(f"incorrect frame {key}")
    yaw, pitch = frame["Rotation"]
    if yaw % 360 != (original["Rotation"][0] + 90 * rotation) % 360 or pitch != original["Rotation"][1]:
        raise ValueError("incorrect frame rotation")


def read_site(folder, area, bounds, expected):
    x0, z0, x1, z1 = area
    frames, stands, observed = [], [], {}
    for cx, cz in product(range(x0 >> 4, (x1 >> 4) + 1), range(z0 >> 4, (z1 >> 4) + 1)):
        entity = saved.anvil_record(folder.parent / "entities", cx, cz)
        if entity["Position"] != (cx, cz) or entity["DataVersion"] != saved.DATA_VERSION:
            raise ValueError("wrong entity chunk")
        frames.extend(e for e in entity["Entities"] if e["id"] == "minecraft:item_frame")
        record = saved.chunk(folder, cx, cz)
        boxes = [b["boxes"] for b in record.get("PumpkinStructureBounds", []) if b["id"] == SHIP]
        if boxes != bounds:
            raise ValueError(f"unexpected ship bounds at {cx} {cz}: {boxes}")
        stands.extend(b for b in record["block_entities"] if b["id"] == "minecraft:brewing_stand")
        sections = saved.sections(record)
        palette = {}
        for pos in expected:
            x, y, z = pos
            if (x >> 4, z >> 4) != (cx, cz):
                continue
            if y >> 4 not in palette:
                palette[y >> 4] = saved.cells(sections[y >> 4]["block_states"], biome=False)
            observed[pos] = palette[y >> 4][(x & 15) + 16 * (z & 15) + 256 * (y & 15)]
    if observed != expected:
        first = next(p for p in expected if observed.get(p) != expected[p])
        raise ValueError(f"wrong state at {first}: {observed.get(first)} != {expected[first]}")
    return stands, frames


def check(native):
    pack = terrain.pinned_pack()
    probes = terrain.read_run(native, pack, java=False,
                              parse_probes=lambda lines: terrain.probe_values(lines, "nullscape-ship.txt"))
    for name, coords in SITES.items():
        present = name == "far"
        if any(probes[name + suffix] != int(present) for suffix in ("_frame", "_restart_frame")):
            raise ValueError(f"{name}: wrong frame count at startup or restart")
        area, hull, turn, rng = site(pack, coords)
        bounds, expected = [], {}
        if present:
            expected, pieces, children = predict(pack, hull, turn, rng)
            x0, z0, x1, z1 = area
            box = (x0, Y_ANCHOR, z0, x1, Y_ANCHOR + hull["size"][1] - 1, z1)
            bounds = [box + box + pieces]
        stands, frames = read_site(native / saved.REGION, area, bounds, expected)
        if present:
            check_loot(children, stands, frames)
            print(f"{name}: {len(expected)} rotated states, stand, frame and both live observations matched")
        elif stands or frames:
            raise ValueError(f"unexpected stand or frame at {name}")
        else:
            print(f"{name}: no-ship control matched; not a loot pass")
    print("Native regression only. No Java terrain height or final ship data compared.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native", type=Path)
    check(parser.parse_args().native)
