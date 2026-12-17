"""Identify a wrong End-spike seed using two stopped nullscape-terrain runs.

    python -B tests/oracle/nullscape_spikes.py <native> <java>

Only the four tower block types in the original mixed-stage 7x7 are tested.
This is not crystal/entity evidence or a substitute for nullscape_saved.py.
"""
import argparse
from collections import Counter
from itertools import product
import math
from pathlib import Path

import nullscape_saved as saved
from nullscape_seed import LegacyRandom, SEED
import nullscape_terrain as terrain

OBSIDIAN, BEDROCK, FIRE, BARS = ("minecraft:" + name for name in ("obsidian", "bedrock", "fire", "iron_bars"))
FIRE_DEFAULT = (FIRE, (("age", "0"), ("east", "false"), ("north", "false"),
                       ("south", "false"), ("up", "false"), ("west", "false")))


def layout(seed):
    rng = LegacyRandom(LegacyRandom(seed).next_long() & 65535)
    sizes = list(range(10))
    for i in range(9, 0, -1):
        j = rng.bounded(i + 1)
        sizes[i], sizes[j] = sizes[j], sizes[i]
    for i, size in enumerate(sizes):
        angle = 2 * (-math.pi + math.pi / 10 * i)
        yield (math.floor(42 * math.cos(angle)), math.floor(42 * math.sin(angle)),
               2 + size // 3, 76 + 3 * size, size in (1, 2))


def model(seed):
    cells = {}
    for x, z, radius, top, guarded in layout(seed):
        for dx, dz in product(range(-radius, radius + 1), repeat=2):
            if dx * dx + dz * dz <= radius * radius + 1:
                for y in range(top):
                    cells[x + dx, y, z + dz] = (OBSIDIAN, ())
        cells[x, top, z] = (BEDROCK, ())
        cells[x, top + 1, z] = (FIRE, ())
        if guarded:
            # Derive connections from horizontal neighbors on this wall or roof.
            cage = {(dx, dy, dz) for dx, dy, dz in product(range(-2, 3), range(4), range(-2, 3))
                    if abs(dx) == 2 or abs(dz) == 2 or dy == 3}
            for dx, dy, dz in cage:
                flags = {"east": (dx + 1, dy, dz) in cage, "north": (dx, dy, dz - 1) in cage,
                         "south": (dx, dy, dz + 1) in cage, "west": (dx - 1, dy, dz) in cage,
                         "waterlogged": False}
                cells[x + dx, top + dy, z + dz] = (BARS, tuple(sorted((k, str(v).lower()) for k, v in flags.items())))
    return cells


def stage(x, z, java):
    # Retained reference rings, deliberately not all Full. Reject changed fixtures.
    radius = max(abs(x), abs(z))
    if radius == 3:
        return "minecraft:initialize_light" if java else "minecraft:light"
    return "minecraft:spawn" if radius == 2 and not java else "minecraft:full"


def snapshot(run, *, java):
    result, stages = {}, Counter()
    for x, z in product(range(-3, 4), repeat=2):
        expected = stage(x, z, java)
        record = saved.chunk(run / saved.REGION, x, z, status=expected)
        stages[expected] += 1
        for y, section in saved.sections(record).items():
            for i, state in enumerate(saved.cells(section["block_states"], biome=False)):
                if state[0] in (OBSIDIAN, BEDROCK, FIRE, BARS):
                    result[x * 16 + i % 16, y * 16 + i // 256, z * 16 + (i // 16) % 16] = state
    print(f"{'Java' if java else 'native'}: {dict(stages)}, {len(result)} tower blocks, "
          f"{sum(v == FIRE_DEFAULT for v in result.values())} explicit default fires")
    return {pos: (FIRE, ()) if value == FIRE_DEFAULT else value for pos, value in result.items()}


def identify(native, java):
    expected = model(SEED)
    if java != expected:
        raise ValueError("reference towers do not match the world seed")
    if native == expected:
        return SEED, {}
    if native != model(0):
        raise ValueError("native towers do not match either candidate; check all states and positions")
    differences = Counter(stage(x // 16, z // 16, False) for x, y, z in native.keys() | java.keys()
                          if native.get((x, y, z)) != java.get((x, y, z)))
    return 0, dict(differences)


def check(native, java):
    saved.check_matching_worlds(native, java)
    pack = terrain.pinned_pack()
    terrain.compare(terrain.read_run(native, pack, java=False), terrain.read_run(java, pack, java=True))
    saved.check_jar(java)
    seed, delta = identify(snapshot(native, java=False), snapshot(java, java=True))
    print(f"Matched ten towers including both cages: native seed {seed}, Java seed {SEED}.")
    print(f"Tower differences by native stage: {delta}. Not a full-chunk or crystal comparison.")
    if delta:
        raise ValueError("wrong tower seed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("native", type=Path)
    parser.add_argument("java", type=Path)
    try:
        check(**vars(parser.parse_args()))
    except (OSError, ValueError, KeyError) as error:
        raise SystemExit(str(error)) from error
