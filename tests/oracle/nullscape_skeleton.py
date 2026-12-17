"""Check two saved Nullscape skeletons using matching 26.3, seed-12345 runs.

Model check from a stopped Java nullscape-terrain.txt capture at StructureStarts:
    python -B tests/oracle/nullscape_skeleton.py <native-skeleton-run> <java-terrain-run>

Direct check when an independently authorized Java nullscape-skeleton.txt
capture already exists:
    python -B tests/oracle/nullscape_skeleton.py <native-skeleton-run> <java-skeleton-run> --java-final

Both inputs are read-only. Use stopped, pinned runs with saved Anvil chunks.
The direct check covers the template positions and other bones in the two
structure bounds, not unrelated terrain, crashed-ship loot, or entire-world parity.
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
AIR = "minecraft:air"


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


def reference(java, pack, *, final=False):
    status = "minecraft:full" if final else "minecraft:structure_starts"
    for site, (coords, origin, rotation, processor) in SITES.items():
        drawn = seed.skeleton_start(pack, coords)
        if drawn != (origin, rotation, "nullscape:skeleton/2", f"nullscape:{processor}"):
            raise ValueError(f"{site}: unexpected release candidate or jigsaw draw: {drawn}")
        record = saved.chunk(java / saved.REGION, *coords, status=status)
        bounds = start(record, site)
        yield site, bounds, predict(pack, site, bounds)


def observe(folder, bounds, expected, *, exact=False):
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
                        if exact:
                            observed[pos] = (block, props)
                        elif block == BONE:
                            observed[pos] = dict(props).get("axis", "missing axis")
                        else:
                            observed[pos] = "air" if block == AIR else block
    return observed


def problems(expected, observed):
    if not expected or not expected.keys() <= observed.keys():
        raise ValueError("incomplete skeleton observation")
    return {p: (expected.get(p, "not a bone"), v) for p, v in observed.items() if expected.get(p) != v}


def final_differences(expected, native, java):
    """Compare observations directly and keep the two independent model controls."""
    wanted = {pos: (AIR, ()) if value == "air" else (BONE, (("axis", value),))
              for pos, value in expected.items()}
    native_model = problems(wanted, native)  # Also requires every template coordinate.
    java_model = problems(wanted, java)
    # A non-template bone is still evidence: do not intersect the two snapshots.
    direct = {p: (native.get(p), java.get(p)) for p in native.keys() | java.keys()
              if native.get(p) != java.get(p)}
    return direct, native_model, java_model


def saved_identity(run):
    """Require the saved seed too, not just the run's current config."""
    def read(path):
        with gzip.open(path, "rb") as file:
            raw = file.read(saved.MAX_NBT + 1)
        if len(raw) > saved.MAX_NBT:
            raise ValueError(f"{path}: oversized metadata")
        return saved.compound(raw)

    world = run / "world"
    data = read(world / "level.dat").get("Data")
    if not isinstance(data, dict) or data.get("DataVersion") != saved.DATA_VERSION:
        raise ValueError(f"{run}: expected 26.3 level.dat")

    seeds = []
    legacy = data.get("WorldGenSettings")
    if legacy is not None:
        if not isinstance(legacy, dict):
            raise ValueError(f"{run}: invalid legacy settings")
        seeds.append(legacy.get("seed"))
    for folder in ("data/minecraft", "dimensions/minecraft/overworld/data/minecraft"):
        path = world / folder / "world_gen_settings.dat"
        if not path.exists():
            continue
        settings = read(path)
        wrapped = [settings[key] for key in ("data", "Data") if key in settings]
        if wrapped:
            if len(wrapped) != 1 or "seed" in settings or not isinstance(wrapped[0], dict):
                raise ValueError(f"{path}: invalid or ambiguous settings")
            settings = wrapped[0]
        if settings.get("DataVersion", saved.DATA_VERSION) != saved.DATA_VERSION:
            raise ValueError(f"{run}: unexpected world generation settings version")
        seeds.append(settings.get("seed"))
    if not seeds or any(type(value) is not int or value != seed.SEED for value in seeds):
        raise ValueError(f"{run}: missing, conflicting or incorrect saved seed")


def read_probes(run, pack, *, java):
    probes = terrain.read_run(run, pack, java=java,
                              parse_probes=lambda lines: terrain.probe_values(lines, "nullscape-skeleton.txt"))
    failed = [key for key, passed in probes.items() if not passed]
    side = "Java" if java else "native"
    print(f"{side}: {len(probes) - len(failed)}/{len(probes)} live/restart probes; failed: {failed}")
    return len(failed)


def check(native, java, *, java_final=False):
    if (native / saved.REGION).resolve() == (java / saved.REGION).resolve():
        raise ValueError("native and Java saves must be separate")
    pack = terrain.pinned_pack()
    saved.check_jar(java)
    failed = read_probes(native, pack, java=False)
    if java_final:
        saved_identity(native)
        saved_identity(java)
        failed += read_probes(java, pack, java=True)
    else:
        terrain.read_run(java, pack, java=True)

    totals = Counter()
    for site, bounds, expected in reference(java, pack, final=java_final):
        observed = observe(native / saved.REGION, bounds, expected, exact=java_final)
        totals["positions"] += len(expected)
        if java_final:
            comparison = observe(java / saved.REGION, bounds, expected, exact=True)
            diffs = final_differences(expected, observed, comparison)
            for kind, delta in zip(("direct", "native model", "Java model"), diffs, strict=True):
                totals[kind] += len(delta)
                print(f"{site}: {len(delta)} {kind} differences; first: {min(delta.items(), default=None)}")
        else:
            diff = problems(expected, observed)
            print(f"{site}: derived {dict(Counter(expected.values()))}, native {dict(Counter(observed.values()))}")
            print(f"{len(diff)} differing or extra positions; first: {min(diff.items(), default=None)}")
            totals["native model"] += len(diff)

    if any(totals[k] for k in ("direct", "native model", "Java model")) or failed:
        raise ValueError(f"direct={totals['direct']}, native/model={totals['native model']}, "
                         f"Java/model={totals['Java model']}; {failed} live probe failures")
    if java_final:
        print(f"Matched {totals['positions']} template positions and no extra bones in "
              f"{len(SITES)} saved Full skeleton bounds. This is not other terrain or loot parity.")
    else:
        print("Matched derived skeleton expectations only. Final Java blocks were not compared.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("native", type=Path)
    parser.add_argument("java", type=Path)
    parser.add_argument("--java-final", action="store_true", help="require final Full chunks and both probe logs")
    args = parser.parse_args()
    try:
        check(args.native, args.java, java_final=args.java_final)
    except (KeyError, OSError, ValueError) as error:
        parser.error(str(error))
