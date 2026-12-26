"""Release-local checks for the random-spread and jigsaw draws used by Nullscape.

This is a deterministic candidate calculation. It does not imply an eligible
biome, a successful start, generated blocks or loot.
"""
import json

SEED = 12345
ROTATIONS = ("NONE", "CLOCKWISE_90", "CLOCKWISE_180", "COUNTERCLOCKWISE_90")


class LegacyRandom:
    """Java Random, including signed low halves in nextLong and nextInt rejection."""
    MULT = 0x5DEECE66D
    MASK = (1 << 48) - 1

    def __init__(self, seed):
        self.state = (seed ^ self.MULT) & self.MASK

    def bits(self, count):
        self.state = (self.state * self.MULT + 11) & self.MASK
        return self.state >> (48 - count)

    def signed_int(self):
        word = self.bits(32)
        return word if word < 1 << 31 else word - (1 << 32)

    def next_long(self):
        value = (self.signed_int() << 32) + self.signed_int()
        return ((value + (1 << 63)) % (1 << 64)) - (1 << 63)

    def bounded(self, bound):
        if not 0 < bound < (1 << 31):
            raise ValueError("invalid nextInt bound")
        if bound & (bound - 1) == 0:
            return bound * self.bits(31) >> 31
        while True:
            bits = self.bits(31)
            value = bits % bound
            if bits - value + bound - 1 < 1 << 31:
                return value


def feature_random(cx, cz):
    scale = LegacyRandom(SEED)
    # The constructor consumes only the low 48 bits of the wrapped long.
    return LegacyRandom(SEED ^ (cx * scale.next_long()) ^ (cz * scale.next_long()))


def candidate(placement, rx, rz):
    spacing = placement["spacing"]
    width = spacing - placement["separation"]
    spread = placement["spread_type"]
    # The codec narrows its JSON number to a Java int before checking the sign.
    salt = placement["salt"] & 0xffffffff
    if (placement["type"] != "minecraft:random_spread" or spread not in ("linear", "triangular")
            or salt >= 1 << 31 or not 0 < width <= spacing):
        raise ValueError("unsupported random-spread settings")
    rng = LegacyRandom(SEED + rx * 341873128712 + rz * 132897987541 + salt)

    def offset():
        value = rng.bounded(width)
        return value if spread == "linear" else (value + rng.bounded(width)) // 2

    return rx * spacing + offset(), rz * spacing + offset()


def element(pack, name, rng):
    pool = json.loads(pack[f"data/nullscape/worldgen/template_pool/{name}.json"])
    weighted = pool["elements"]
    draw = rng.bounded(sum(piece["weight"] for piece in weighted))
    for piece in weighted:
        draw -= piece["weight"]
        if draw < 0:
            if piece["element"]["projection"] != "rigid":
                raise ValueError("unexpected projection")
            return piece["element"]
    raise ValueError("empty start pool")


def skeleton_start(pack, coords):
    """Reconstruct the start *before* examining either saved world."""
    placement = json.loads(pack["data/nullscape/worldgen/structure_set/dragon_skeleton.json"])["placement"]
    structure = json.loads(pack["data/nullscape/worldgen/structure/dragon_skeleton.json"])
    cx, cz = coords
    spacing = placement["spacing"]
    if candidate(placement, cx // spacing, cz // spacing) != coords:
        raise ValueError("not a skeleton candidate")
    height = structure["start_height"]
    if (height["type"] != "minecraft:uniform" or structure["start_pool"] != "nullscape:dragon_skeleton"
            or "project_start_to_heightmap" in structure):
        raise ValueError("unexpected skeleton start settings")
    rng = feature_random(cx, cz)
    low = height["min_inclusive"]["absolute"]
    high = height["max_inclusive"]["absolute"]
    # A rigid single-piece pool element has a ground-level delta of one.
    origin = (cx * 16, low + rng.bounded(high - low + 1) - 1, cz * 16)
    rotation = ROTATIONS[rng.bounded(4)]
    piece = element(pack, "dragon_skeleton", rng)
    return origin, rotation, piece["location"], piece["processors"]
