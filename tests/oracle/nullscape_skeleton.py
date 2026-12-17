"""Check two native Nullscape skeletons against retained 26.3 Java START records.

Use nullscape_terrain.py stage, then nullscape-skeleton.txt in a fresh, native-only
Anvil/ZLib run with -Seed 12345 -Keep. Reuse the stopped nullscape-terrain.txt
Java reference; do not relaunch it. Run:

    python tests/oracle/nullscape_skeleton.py <native-skeleton-run> <java-terrain-run>

The reference recorded structure_starts, not final blocks, at these positions.
The release template, transforms and processor determine an expectation, not a
claim about subsequent Java world changes. Never use this as final Java parity.
"""
import argparse
from collections import Counter
import gzip
import json
from pathlib import Path
import struct

import nullscape_saved as saved
import nullscape_seed as seed
import nullscape_terrain as terrain

SITES = {
    "west": ((-387, -82), (-6192, 119, -1312), "CLOCKWISE_180", "disintegrate_50"),
    "east": ((113, -18), (1808, 116, -288), "COUNTERCLOCKWISE_90", "disintegrate_80"),
}
BONE = "minecraft:bone_block"


def sample(position):
    """26.3 RuleProcessor: Mth.getSeed -> LegacyRandomSource.nextFloat()."""
    x, y, z = position
    # X multiplication wraps as int *before* widening, unlike Z.
    x_term = ((x * 3129871 + (1 << 31)) % (1 << 32)) - (1 << 31)
    term = x_term ^ (z * 116129781) ^ y
    seed = (term * term * 42317861 + term * 11) >> 16
    # Only the low 48 bits after the shift enter java.util.Random.
    n = ((seed ^ 0x5DEECE66D) * 0x5DEECE66D + 11) & ((1 << 48) - 1)
    return (n >> 24) / (1 << 24)


def rotate(pos, axis, rotation):
    x, y, z = pos
    if rotation == "CLOCKWISE_180":
        return (-x, y, -z), axis
    if rotation == "COUNTERCLOCKWISE_90":
        return (z, y, -x), {"x": "z", "y": "y", "z": "x"}[axis]
    raise ValueError(f"unsupported rotation {rotation}")

def start(record, site):
    coords, origin, rotation, processor = SITES[site]
    skeleton = record["structures"]["starts"]["nullscape:dragon_skeleton"]
    if (skeleton["id"] != "nullscape:dragon_skeleton"
            or (skeleton["ChunkX"], skeleton["ChunkZ"]) != coords or len(skeleton["Children"]) != 1):
        raise ValueError(f"{site}: wrong skeleton start")
    part = skeleton["Children"][0]
    element = part["pool_element"]
    if (part["id"] != "minecraft:jigsaw" or element["location"] != "nullscape:skeleton/2"
            or element["processors"] != f"nullscape:{processor}" or element["projection"] != "rigid"
            or tuple(part["Pos" + k] for k in "XYZ") != origin or part["rotation"] != rotation):
        raise ValueError(f"{site}: changed skeleton piece")
    return tuple(part["BB"])


def predict(pack, site, bounds):
    _, origin, rotation, processor = SITES[site]
    template = saved.compound(gzip.decompress(pack["data/nullscape/structure/skeleton/2.nbt"]))
    # These are pin-checked release files, not arbitrary NBT/JSON supplied to this reader.
    rules = json.loads(pack[f"data/nullscape/worldgen/processor_list/{processor}.json"])
    rule = rules["processors"][0]["rules"][0]
    chance = struct.unpack(">f", struct.pack(">f", rule["input_predicate"]["probability"]))[0]
    if (template["size"] != [44, 47, 44] or template["entities"] or len(template["blocks"]) != 434
            or rule["input_predicate"]["block"] != BONE or rule["output_state"]["id"] != "minecraft:air"):
        raise ValueError("unexpected skeleton template or processor")
    opposite, _ = rotate((43, 46, 43), "y", rotation)
    corner = tuple(a + b for a, b in zip(origin, opposite))
    box = tuple(f(a, b) for f in (min, max) for a, b in zip(origin, corner))
    if box != bounds:
        raise ValueError(f"{site}: inconsistent rotation or bounds")
    positions = {}
    for block in template["blocks"]:
        entry = template["palette"][block["state"]]
        if entry["Name"] != BONE:
            raise ValueError("unexpected skeleton palette")
        offset, axis = rotate(block["pos"], entry["Properties"]["axis"], rotation)
        world = tuple(a + b for a, b in zip(origin, offset))
        if world in positions or any(not bounds[i] <= world[i] <= bounds[i+3] for i in range(3)):
            raise ValueError("duplicate or invalid skeleton position")
        positions[world] = "air" if sample(world) < chance else axis
    return positions


def reference(java, pack):
    saved.check_jar(java)
    terrain.read_run(java, pack, java=True)
    for site, (coords, origin, rotation, processor) in SITES.items():
        drawn = seed.skeleton_start(pack, coords)
        if drawn != (origin, rotation, "nullscape:skeleton/2", f"nullscape:{processor}"):
            raise ValueError(f"{site}: unexpected release candidate or jigsaw draw: {drawn}")
        record = saved.chunk(java / saved.REGION, *coords, status="minecraft:structure_starts")
        bounds = start(record, site)
        yield site, bounds, predict(pack, site, bounds)


def observe(folder, bounds, expected):
    """Inspect full chunks only. Include unexpected bones anywhere inside the box."""
    x0, y0, z0, x1, y1, z1 = bounds
    observed = {}
    for cx in range(x0 >> 4, (x1 >> 4) + 1):
        for cz in range(z0 >> 4, (z1 >> 4) + 1):
            sections = saved.sections(saved.chunk(folder, cx, cz))
            for cy in range(y0 >> 4, (y1 >> 4) + 1):
                blocks = saved.cells(sections[cy]["block_states"], biome=False)
                for i, (block, props) in enumerate(blocks):
                    x, y, z = pos = (16 * cx + i % 16, 16 * cy + i // 256, 16 * cz + i // 16 % 16)
                    if pos in expected or (block == BONE and x0 <= x <= x1 and y0 <= y <= y1 and z0 <= z <= z1):
                        if block == BONE:
                            observed[pos] = dict(props).get("axis", "missing axis")
                        else:
                            observed[pos] = "air" if block == "minecraft:air" else block
    return observed


def problems(expected, observed):
    if not expected or not expected.keys() <= observed.keys():
        raise ValueError("incomplete skeleton observation")
    return {p: (expected.get(p, "not a bone"), v) for p, v in observed.items() if expected.get(p) != v}


def check(native, java):
    pack = terrain.pinned_pack()
    probes = terrain.read_run(native, pack, java=False,
                              parse_probes=lambda lines: terrain.probe_values(lines, "nullscape-skeleton.txt"))
    failed = [key for key, passed in probes.items() if not passed]
    print(f"{len(probes) - len(failed)}/{len(probes)} live/restart probes; failed: {failed}")
    count = 0
    for site, bounds, expected in reference(java, pack):
        observed = observe(native / saved.REGION, bounds, expected)
        diff = problems(expected, observed)
        print(f"{site}: derived {dict(Counter(expected.values()))}, native {dict(Counter(observed.values()))}")
        print(f"{len(diff)} differing or extra positions; first: {next(iter(sorted(diff.items())), None)}")
        count += len(diff)
    if count or failed:
        raise ValueError(f"{count} saved differences; {len(failed)} live probe failures")
    print("Matched derived skeleton expectations only. Final Java blocks were not saved.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("native", type=Path)
    parser.add_argument("java", type=Path)
    args = parser.parse_args()
    try:
        check(args.native, args.java)
    except (KeyError, OSError, ValueError) as error:
        parser.error(str(error))
