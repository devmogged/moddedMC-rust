"""Diagnose the seed-12345 Nullscape chorus seam from stopped runs.

    python -B tests/oracle/nullscape_chorus.py <native> <java>

This narrow comparison requires the original two Spawn-stage neighbors
on native and Full on Java, and tests two possible decoration orders. The
almost identical tall plants intersect in *neighbor* chunks; it is not enough
to compare the four blocks visible in the full grid. Never count a partial
neighbor as full, or a matching model as a trace of either server's scheduler.
Run nullscape_saved.py separately for the strict 36-chunk comparison.
"""
import argparse
from collections import Counter
from itertools import product
import math
from pathlib import Path
import zlib

import nullscape_saved as saved
from nullscape_seed import LegacyRandom, SEED
import nullscape_terrain as terrain

NORTH, SOUTH = (124, -19), (124, -18)
BORDER = (123, -18)
QUADRATIC, VARIATION = 5, 6  # kH65SjXk, decoration step 9
MASK = (1 << 64) - 1
SIDES = ((0, -1, "north"), (1, 0, "east"), (0, 1, "south"), (-1, 0, "west"))
PLANT, FLOWER = "minecraft:chorus_plant", "minecraft:chorus_flower"


def mix(value):
    value = (value ^ (value >> 30)) * 0xbf58476d1ce4e5b9 & MASK
    value = (value ^ (value >> 27)) * 0x94d049bb133111eb & MASK
    return value ^ (value >> 31)


def rotate(value, n):
    return ((value << n) | (value >> (64 - n))) & MASK


class Decoration:
    """WorldgenRandom uses the high bits of one xoroshiro128++ draw per call."""
    def __init__(self, seed):
        initial = (seed ^ 0x6a09e667f3bcc909) & MASK
        self.a, self.b = mix(initial), mix((initial + 0x9e3779b97f4a7c15) & MASK)
        self.draws = 0

    def bits(self, count):
        a, b = self.a, self.b
        result = (rotate((a + b) & MASK, 17) + a) & MASK
        b ^= a
        self.a = (rotate(a, 49) ^ b ^ (b << 21)) & MASK
        self.b = rotate(b, 28)
        self.draws += 1
        return result >> (64 - count)

    def odd_long(self):
        high, low = self.bits(32), self.bits(32)
        # Java adds the signed low word. Do not concatenate unsigned halves.
        return ((high << 32) + (low if low < 1 << 31 else low - (1 << 32))) | 1


def feature_rng(chunk, index):
    x, z = chunk
    rng = Decoration(SEED)
    population = (16 * x * rng.odd_long() + 16 * z * rng.odd_long()) ^ SEED
    return Decoration(population + 90000 + index)


def permutation():
    rng = LegacyRandom(2345)  # fixed foliage sampler, not the world seed
    for _ in range(3):
        rng.bits(26)
        rng.bits(27)
    table = list(range(256))
    for i in range(256):
        j = i + rng.bounded(256 - i)
        table[i], table[j] = table[j], table[i]
    return table


PERM = permutation()
GRADIENTS = ((1, 1), (-1, 1), (1, -1), (-1, -1),
             (1, 0), (-1, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (0, 1), (0, -1))


def noise(x, z):
    """One unshifted 2D simplex octave for the two noise_based_count modifiers."""
    skew = (x + z) * ((math.sqrt(3) - 1) / 2)
    i, j = math.floor(x + skew), math.floor(z + skew)
    step = (3 - math.sqrt(3)) / 6
    u, v = x - (i - (i + j) * step), z - (j - (i + j) * step)

    def corner(dx, dz):
        a, b = u - dx + (dx + dz) * step, v - dz + (dx + dz) * step
        idx = PERM[(i + dx + PERM[(j + dz) & 255]) & 255] % 12
        gx, gz = GRADIENTS[idx]
        return max(0, .5 - a * a - b * b) ** 4 * (gx * a + gz * b)

    return 70 * (corner(0, 0) + corner(int(u > v), int(v >= u)) + corner(1, 1))


def attempts(index, x, z):
    if index == QUADRATIC:
        rates = ((1563, .2, 17), (1800, 0, 18))
    elif index == VARIATION:
        rates = ((250, 0, 17), (1350, 0, 1))
    else:
        raise ValueError("unexpected chorus feature")
    return math.prod(max(0, math.ceil((noise(x / scale, z / scale) + offset) * amount))
                     for scale, offset, amount in rates)


def placements(chunk, index, heights, occupied):
    """Only for the verified single, unbroken End Stone layer at these sites."""
    cx, cz = chunk
    rng = feature_rng(chunk, index)
    sites = []
    for i in range(120):
        x, z = 16 * cx + rng.bits(4), 16 * cz + rng.bits(4)
        pos = (x, heights[x, z], z)
        # A chorus plant does not raise MOTION_BLOCKING. Its occupied base
        # suppresses this site *before* noise or rarity draws are consumed.
        if pos not in occupied:
            sites.append((i, pos))
    for _ in range(240):  # count_on_every_layer also tries an empty second layer
        rng.bits(4)
    threshold = 3500 if index == QUADRATIC else 350
    for i, pos in sites:
        for _ in range(attempts(index, pos[0], pos[2])):
            if rng.bits(24) * threshold < 1 << 24:
                # Growth consumes the same random stream before the next try.
                yield i, pos, rng


def grow(blocks, start, rng):
    """Record growth-time connections, not a graph rebuilt from the final blocks."""
    x0, _, z0 = start

    def plant(x, y, z):
        faces = {"down": (x, y - 1, z) in blocks, "up": (x, y + 1, z) in blocks}
        for dx, dz, name in SIDES:
            faces[name] = blocks.get((x + dx, y, z + dz), (None,))[0] in (PLANT, FLOWER)
        blocks[x, y, z] = (PLANT, tuple(sorted((k, str(v).lower()) for k, v in faces.items())))

    def clear(x, y, z, parent=None):
        return all(p == parent or p not in blocks
                   for p in ((x + dx, y, z + dz) for dx, dz, _ in SIDES))

    def branch(x, y, z, depth):
        for _ in range(1 + rng.bits(2) + (depth == 0)):
            if not clear(x, y + 1, z):
                return
            y += 1
            plant(x, y, z)
            plant(x, y - 1, z)
        branched = False
        if depth < 4:
            for _ in range(rng.bits(2) + (depth == 0)):
                dx, dz, _ = SIDES[rng.bits(2)]
                a, b = x + dx, z + dz
                if (max(abs(a - x0), abs(b - z0)) >= 8 or (a, y, b) in blocks
                        or (a, y - 1, b) in blocks or not clear(a, y, b, (x, y, z))):
                    continue
                branched = True
                plant(a, y, b)
                plant(x, y, z)
                branch(a, y, b, depth + 1)
        if not branched:
            blocks[x, y, z] = (FLOWER, (("age", "5"),))

    if start not in blocks:
        plant(*start)
        branch(*start, 0)


def grow_selected(blocks, candidates, labels, traces, *, audit_tail=False):
    """Grow only the known roots and optionally inspect the next rarity hit.

    A rarity hit is a candidate, not proof that growth succeeds. Do not call
    grow on an extra candidate: its neighboring ground may be unobserved.
    """
    for label, (i, pos, rng) in zip(labels, candidates):
        traces[label] = (i, pos, rng.draws - 1)
        grow(blocks, pos, rng)
    if audit_tail:
        candidate = next(candidates, None)
        if candidate is not None:
            i, pos, rng = candidate
            return i, pos, rng.draws - 1
    return None


def simulate(heights, order, *, extra_candidates=None):
    # Heights are taken only from saved ground, never observed plant locations.
    # Lower blocks cannot affect growth (the deep-layer predicate was verified).
    blocks = {(x, y, z): ("minecraft:end_stone", ())
              for (x, z), top in heights.items() for y in range(42, top)}
    traces, result = {}, {}
    for chunk in order:
        if chunk == SOUTH:
            for step, (i, pos, rng) in enumerate(placements(chunk, QUADRATIC, heights, blocks)):
                if step == 1:
                    traces["occupied"] = (i, pos, rng.draws - 1)
                grow(blocks, pos, rng)
        index = VARIATION if chunk == SOUTH else QUADRATIC
        before = set(blocks)
        labels = ("south",) if chunk == SOUTH else ("north", "stump")
        extra = grow_selected(
            blocks, placements(chunk, index, heights, blocks), labels, traces,
            audit_tail=extra_candidates is not None,
        )
        if extra_candidates is not None:
            extra_candidates[chunk] = extra
        result.update((p, blocks[p]) for p in blocks.keys() - before)
    return traces, result


def snapshot(run, *, java):
    heights, plants, stages = {}, {}, {}
    for cx, cz in (NORTH, SOUTH, BORDER):
        # Only the border itself belonged to the original full 3x3 grid.
        stage = "minecraft:full" if java or (cx, cz) == BORDER else "minecraft:spawn"
        data = saved.chunk(run / saved.REGION, cx, cz, status=stage)
        stages[cx, cz] = stage
        sections = saved.sections(data)
        columns = [[] for _ in range(256)]
        for level, section in sections.items():
            if (cx, cz) != BORDER and level == 2:
                if set(saved.cells(section["biomes"], biome=True)) != {"minecraft:end_highlands"}:
                    raise ValueError("different ground biome")
            for i, block in enumerate(saved.cells(section["block_states"], biome=False)):
                y = level * 16 + i // 256
                if block[0] == "minecraft:end_stone":
                    columns[i % 256].append(y)
                elif block[0] in (PLANT, FLOWER):
                    plants[cx * 16 + i % 16, y, cz * 16 + (i // 16) % 16] = block
                elif block[0] != "minecraft:air":
                    raise ValueError(f"unexpected seam terrain: {block[0]}")
        if (cx, cz) != BORDER:
            motion = data["Heightmaps"]["MOTION_BLOCKING"]
            if len(motion) != 37:
                raise ValueError("expected 256 nine-bit motion heights")
            for i, ys in enumerate(columns):
                top = (motion[i // 7] >> (9 * (i % 7))) & 511
                if (len(ys) < 10 or max(ys) - min(ys) + 1 != len(ys)
                        or top != max(ys) + 1 or not 43 <= top <= 46):
                    raise ValueError("not the verified single layer over deep End Stone")
                heights[cx * 16 + i % 16, cz * 16 + i // 16] = top
    return heights, plants, stages


def mismatch_summary(positions, native, reference, stages=None):
    """One exact observed chorus-state witness per saved chunk, not a time trace."""
    counts, first = Counter(), {}
    for pos in sorted(positions):
        x, _, z = pos
        chunk = x // 16, z // 16
        counts[chunk] += 1
        first.setdefault(chunk, pos)

    def side(data, saved_stages, chunk, pos):
        stage = saved_stages.get(chunk, "saved stage unavailable")
        state = repr(data[pos]) if pos in data else "not a chorus block"
        return f"{stage} {state}"

    native_stages, java_stages = stages if stages is not None else ({}, {})
    return "; ".join(
        f"{chunk}: {count}, first {first[chunk]}, "
        f"native [{side(native, native_stages, chunk, first[chunk])}], "
        f"Java [{side(reference, java_stages, chunk, first[chunk])}]"
        for chunk, count in sorted(counts.items())
    ) or "none"


def explain(heights, native, reference, *, stages=None):
    north_extra, south_extra = {}, {}
    trace, north = simulate(heights, (NORTH, SOUTH), extra_candidates=north_extra)
    reverse_trace, south = simulate(heights, (SOUTH, NORTH), extra_candidates=south_extra)
    if trace != reverse_trace or set(trace) != {"north", "stump", "south", "occupied"}:
        raise ValueError("inconclusive: the roots or draws changed")
    domain = north.keys() | south.keys()
    if (len(north), len(south), len(domain)) != (68, 62, 81):
        raise ValueError("inconclusive: different model coverage")

    def identify(data):
        if data.get(trace["occupied"][1], (None,))[0] != PLANT:
            raise ValueError("inconclusive: missing earlier quadratic plant")
        matches = [name for name, result in (("north-first", north), ("south-first", south))
                   if all(data.get(p) == result.get(p) for p in domain)]
        if len(matches) != 1:
            raise ValueError("inconclusive: seam does not match either growth order")
        return matches[0]

    orders = identify(native), identify(reference)
    delta = {p for p in native.keys() | reference.keys() if native.get(p) != reference.get(p)}
    outside = delta - domain
    if outside:
        # Keep an unexplained mismatch a hard failure. Do not attribute a whole
        # neighboring chunk to the two trees just because their own sites match.
        counts = Counter((x // 16, z // 16) for x, _, z in outside)
        by_chunk = ", ".join(f"{chunk}: {count}" for chunk, count in sorted(counts.items()))
        def tail_summary(extra):
            names = ("north quadratic", "south variation")
            return ", ".join(
                f"{name}: {extra.get(chunk) or 'no further hit'}"
                for name, chunk in zip(names, (NORTH, SOUTH))
            )

        raise ValueError(
            f"inconclusive: native {orders[0]}, Java {orders[1]} on {len(domain)} modeled "
            f"positions only; {len(outside)} additional chorus differences outside the model "
            f"(first {min(outside)}; counts by chunk: {by_chunk}). "
            "First extra rarity-hit candidates after modeled roots "
            "(attempt, position, draw; not grown): "
            f"north-first [{tail_summary(north_extra)}]; "
            f"south-first [{tail_summary(south_extra)}]. "
            "Saved mismatch witnesses (first lexicographic coordinate per chunk; not a scheduler trace): "
            f"modeled [{mismatch_summary(delta & domain, native, reference, stages)}]; "
            f"unmodeled [{mismatch_summary(outside, native, reference, stages)}]."
        )
    return trace, orders, len(domain), delta


def check(native, java):
    saved.check_matching_worlds(native, java)
    pack = terrain.pinned_pack()
    terrain.compare(terrain.read_run(native, pack, java=False), terrain.read_run(java, pack, java=True))
    saved.check_jar(java)
    heights, observed, stages = snapshot(native, java=False)
    expected_heights, reference, java_stages = snapshot(java, java=True)
    if heights != expected_heights:
        raise ValueError("different ground heights")
    saved_stages = stages, java_stages
    trace, orders, size, delta = explain(heights, observed, reference, stages=saved_stages)
    for name, (attempt, pos, draw) in sorted(trace.items()):
        print(f"{name}: attempt {attempt}, root {pos}, rarity draw {draw} (zero-based)")
    print(f"Matched {size} candidate positions including air: native {orders[0]}, Java {orders[1]}.")
    counts = Counter(stages[x // 16, z // 16] for x, _, z in delta)
    print(f"Differing chorus states by native stage: {dict(counts)}. Not a scheduler trace.")
    if delta:
        print("Saved mismatch witnesses (first lexicographic coordinate per chunk; not a scheduler trace): "
              + mismatch_summary(delta, observed, reference, saved_stages))
        raise ValueError("chorus seam differs; partial neighbors are not full-chunk evidence")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("native", type=Path)
    parser.add_argument("java", type=Path)
    args = parser.parse_args()
    try:
        check(args.native, args.java)
    except (KeyError, OSError, TypeError, ValueError, zlib.error) as error:
        raise SystemExit(str(error)) from error
