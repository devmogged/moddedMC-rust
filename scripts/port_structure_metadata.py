"""Raw native structure placement, spawn and Jigsaw metadata review helpers."""

from port_crafting import item
from port_jar import CONDITIONS

MAX_NATIVE_I32 = (1 << 31) - 1
_MAX_FINITE_F32 = float.fromhex("0x1.fffffep+127")


def key(value):
    if not isinstance(value, str) or not value or len(value) > 256:
        raise ValueError("invalid structure reference")
    return item(value if ":" in value else "minecraft:" + value)


def entries(value):
    if not isinstance(value, list):
        raise ValueError("expected a list")
    return value


def obj(value):
    if not isinstance(value, dict):
        raise ValueError("expected an object")
    if value.keys() & CONDITIONS:
        raise ValueError("conditional data")
    return value


def native_i32(value, label):
    if type(value) is not int or not -MAX_NATIVE_I32 - 1 <= value <= MAX_NATIVE_I32:
        raise ValueError(f"invalid {label}")
    return value


def raw_placement_metadata(placement):
    # Native salt deserialization deliberately matches Gson intValue:
    # read an i64 and reinterpret the low 32 bits as a nonnegative i32.
    # Do not truncate or rewrite the source bytes here.
    salt = placement.get("salt")
    if type(salt) is not int or not -(1 << 63) <= salt < (1 << 63) or salt & (1 << 31):
        raise ValueError("invalid raw structure placement salt")
    if "locate_offset" in placement:
        offset = entries(placement["locate_offset"])
        if len(offset) != 3 or any(type(value) is not int or not -16 <= value <= 16 for value in offset):
            raise ValueError("invalid structure locate_offset")
    method = placement.get("frequency_reduction_method")
    if method is not None and method not in ("default", "legacy_type_1", "legacy_type_2", "legacy_type_3"):
        raise ValueError("unsupported structure frequency reduction method")
    frequency = placement.get("frequency")
    if frequency is not None and (type(frequency) not in (int, float) or not 0 <= frequency <= 1):
        raise ValueError("invalid structure placement frequency")
    spread = placement.get("spread_type")
    if spread is not None and spread not in ("linear", "triangular"):
        raise ValueError("unsupported random-spread distribution")


def raw_vertical_anchor(value):
    if type(value) is int:
        kind, coordinate = "absolute", value
    else:
        anchor = obj(value)
        names = [name for name in ("absolute", "above_bottom", "below_top", "relative_to_sea_level")
                 if name in anchor]
        if len(names) != 1:
            raise ValueError("ambiguous or missing vertical anchor")
        kind = names[0]
        coordinate = anchor[kind]
    if type(coordinate) is not int or not -(1 << 15) <= coordinate < (1 << 15):
        raise ValueError("invalid native i16 vertical anchor")
    return kind, coordinate


def raw_height_provider(value):
    if type(value) is int:
        raw_vertical_anchor(value)
        return
    provider = obj(value)
    kind = provider.get("type")
    if kind is None:
        raw_vertical_anchor(provider)
        return
    kind = key(kind)
    if kind == "minecraft:constant":
        raw_vertical_anchor(provider.get("value"))
        return
    if kind not in ("minecraft:uniform", "minecraft:trapezoid", "minecraft:very_biased_to_bottom"):
        raise ValueError(f"unsupported structure height provider {kind}")
    low_kind, low = raw_vertical_anchor(provider.get("min_inclusive"))
    high_kind, high = raw_vertical_anchor(provider.get("max_inclusive"))
    # Same-kind anchors share the dimension base, so their order is known.
    # below_top resolves as top - offset; every other anchor increases with
    # its offset. Native silently returns the minimum for an inverted range.
    # Mixed anchor kinds still depend on the actual generating dimension.
    if low_kind == high_kind and (low < high if low_kind == "below_top" else low > high):
        raise ValueError("inverted structure height range")
    if kind == "minecraft:trapezoid":
        if (plateau := provider.get("plateau")) is not None:
            if native_i32(plateau, "structure height plateau") < 0:
                raise ValueError("negative structure height plateau")
    elif kind == "minecraft:very_biased_to_bottom":
        if (inner := provider.get("inner")) is not None:
            # Native stores a NonZero<u32>, casts it to i32 in the sampler,
            # then computes max_y - min_y - inner + 1. Reserve enough
            # signed range for any native i16 anchor / i8 min_y / u16 height
            # combination. This is conservative input review, not a Java
            # codec maximum or a dimension-specific placement assertion.
            if type(inner) is not int or not 1 <= inner <= MAX_NATIVE_I32 - (1 << 18):
                raise ValueError("review unsupported structure height inner")


def spawn_count_alias(entry, field, legacy):
    names = [name for name in (field, legacy) if name in entry]
    if len(names) > 1:
        raise ValueError("ambiguous structure spawn count alias")
    return entry[names[0]] if names else None


def raw_structure_spawn(entry):
    row = obj(entry)
    key(row.get("type"))
    weight = row.get("weight")
    if type(weight) is not int or not 1 <= weight <= MAX_NATIVE_I32:
        raise ValueError("invalid structure spawn weight")
    old_low = spawn_count_alias(row, "min_count", "minCount")
    old_high = spawn_count_alias(row, "max_count", "maxCount")
    count = row.get("count")
    if count is None:
        low = 1 if old_low is None else old_low
        high = 1 if old_high is None else old_high
    else:
        # Native prefers count and otherwise defaults legacy endpoints
        # independently. Refuse ambiguous or malformed authored intent.
        if old_low is not None or old_high is not None:
            raise ValueError("ambiguous modern and legacy structure spawn count")
        if type(count) is int:
            low = high = count
        else:
            count = obj(count)
            if (count.get("type") not in (None, "uniform", "minecraft:uniform")
                    or not {"min_inclusive", "max_inclusive"} & count.keys()):
                raise ValueError("unsupported structure spawn count provider")
            low = count.get("min_inclusive", 1)
            high = count.get("max_inclusive", low)
    # The native pack loop uses signed max-min and default-to-one conversion.
    # Keep the established port_spawns importer review bound (1..1024),
    # without claiming this is the native codec's maximum.
    if type(low) is not int or type(high) is not int or not 1 <= low <= high <= 1024:
        raise ValueError("review invalid or excessive structure spawn count")


def raw_structure_spawn_overrides(structure):
    categories = ("monster", "creature", "ambient", "axolotls", "underground_water_creature",
                  "water_creature", "water_ambient", "misc")
    for category, value in obj(structure.get("spawn_overrides", {})).items():
        if category not in categories:
            # Native conversion drops unknown categories.
            raise ValueError(f"unsupported structure spawn category {category}")
        override = obj(value)
        if override.get("bounding_box") not in ("piece", "full"):
            # Any non-piece string currently silently becomes Full.
            raise ValueError("unsupported structure spawn bounding box")
        for entry in entries(override.get("spawns")):
            raw_structure_spawn(entry)


def raw_jigsaw_metadata(structure):
    # The registry requires step; the generation entry point also requires
    # size, and clamps out-of-range depth rather than honoring it.
    steps = ("raw_generation", "lakes", "local_modifications", "underground_structures",
             "surface_structures", "strongholds", "underground_ores", "underground_decoration",
             "fluid_springs", "vegetal_decoration", "top_layer_modification")
    if structure.get("step") not in steps:
        raise ValueError("missing or unsupported structure generation step")
    size = structure.get("size")
    if type(size) is not int or not 0 <= size <= 20:
        raise ValueError("missing or unsupported Jigsaw depth")
    adaptation = structure.get("terrain_adaptation")
    if adaptation is not None and adaptation not in ("none", "beard_thin", "beard_box", "bury", "encapsulate"):
        raise ValueError("unsupported structure terrain adaptation")
    start_height, height = structure.get("start_height"), structure.get("height")
    if start_height is not None and height is not None:
        raise ValueError("ambiguous structure start_height and height")
    if (provider := start_height if start_height is not None else height) is not None:
        raw_height_provider(provider)
    # The native Jigsaw path currently uses only the presence of this
    # field with its world-surface sampler, not a caller-selected heightmap.
    if structure.get("project_start_to_heightmap") not in (None, "WORLD_SURFACE_WG"):
        raise ValueError("review unsupported Jigsaw start projection")
    if structure.get("liquid_settings") not in (None, "apply_waterlogging", "ignore_waterlogging"):
        raise ValueError("unsupported Jigsaw liquid setting")
    if (name := structure.get("start_jigsaw_name")) is not None:
        key(name)
    expansion = structure.get("use_expansion_hack")
    if expansion is not None and type(expansion) is not bool:
        raise ValueError("invalid Jigsaw expansion flag")
    if (distance := structure.get("max_distance_from_center")) is not None:
        if type(distance) is int:
            horizontal = vertical = distance
        else:
            axes = obj(distance)
            horizontal = axes.get("horizontal")
            vertical = axes.get("vertical", 4064)  # native MaxDistanceJson Y_SIZE
        # The engine refuses horizontal values >128. A vertical value
        # outside its default dimension reach requires explicit review
        # rather than certification of arbitrary coordinate arithmetic.
        if type(horizontal) is not int or not 0 <= horizontal <= 128:
            raise ValueError("unsupported horizontal Jigsaw range")
        if type(vertical) is not int or not 0 <= vertical <= 4064:
            raise ValueError("review vertical Jigsaw range outside safe admission")
    if (padding := structure.get("dimension_padding")) is not None:
        if type(padding) is not int or not 0 <= padding <= 4064:
            raise ValueError("review Jigsaw dimension padding outside safe admission")
    raw_structure_spawn_overrides(structure)
    # Native StructureStruct does not deserialize either placement predicate
    # field. Preserve the authored bytes but require review rather than certify
    # a structure whose terrain condition would be silently discarded.
    if any(structure.get(field) is not None for field in ("predicate", "predicates")):
        raise ValueError("review unsupported Jigsaw placement predicates")
    # The native reader deserializes the complete shared StructureStruct before
    # choosing a generator, including optional fields used by other types.
    # Preserve absent/null Options and ordinary typed values, but do not stage
    # a malformed ignored field that would prevent native deserialization.
    for field, allowed in (
            ("is_beached", (bool,)), ("mineshaft_type", (str,)), ("biome_temp", (str,)),
            ("cluster_probability", (int, float)), ("large_probability", (int, float))):
        value = structure.get(field)
        if value is not None and type(value) not in allowed:
            raise ValueError(f"review invalid shared structure field {field}")
    # Both ignored probability fields are Option<f32> in the shared native
    # structure model. Review any magnitude outside finite binary32 rather
    # than admit arbitrary Python integers the native JSON reader may reject.
    # This is conservative admission, not a probability or codec range.
    for field in ("cluster_probability", "large_probability"):
        value = structure.get(field)
        if value is not None and not -_MAX_FINITE_F32 <= value <= _MAX_FINITE_F32:
            raise ValueError(f"review shared structure field {field} outside finite f32 admission")
    # setups is a defaulted Vec, not an Option. Only the absent/empty form is
    # admitted for Jigsaw; portal-specific setup contents require review.
    if "setups" in structure and structure["setups"] != []:
        raise ValueError("review unsupported Jigsaw setups")


