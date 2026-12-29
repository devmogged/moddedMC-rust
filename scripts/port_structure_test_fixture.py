"""Owned synthetic structure NBT, metadata, pool and alias fixture builders."""

import gzip
import struct


def other_newlines(raw):
    return raw.replace(b"\r\n", b"\n") if b"\r\n" in raw else raw.replace(b"\n", b"\r\n")


def name(value):
    return struct.pack(">H", len(value)) + value.encode("ascii")


def string(k, v):
    return b"\x08" + name(k) + name(v)


def compounds(k, *values):
    return b"\x09" + name(k) + struct.pack(">bi", 10, len(values)) + b"".join(v + b"\0" for v in values)


def template(target, loot=None):
    # A jigsaw block followed by its link. Also exercise nested lists and uninteresting NBT fields.
    body = b"\x0a\0\0\x09" + name("size") + struct.pack(">biiii", 3, 3, 1, 1, 1)
    body += compounds("palette", string("Name", "minecraft:jigsaw"))
    data = string("id", "minecraft:jigsaw") + string("pool", target)
    if loot:
        data += string("LootTable", loot)
    pos = b"\x09" + name("pos") + struct.pack(">biiii", 3, 3, 0, 0, 0)
    state = b"\x03" + name("state") + bytes(4)
    body += compounds("blocks", pos + state + b"\x0a" + name("nbt") + data + b"\0")
    return gzip.compress(body + b"\0", mtime=0)


def template_pool_fields(palettes, state_fields, *, palette_last=False, nbt_first=False):
    """Small compressed NBT fixture with explicit state indices and tag ordering."""
    body = b"\x0a\0\0\x09" + name("size") + struct.pack(">biiii", 3, 3, max(len(state_fields), 1), 1, 1)
    if len(palettes) == 1:
        palette = compounds("palette", *(string("id", block) for block in palettes[0]))
    else:
        palette = b"\x09" + name("palettes") + struct.pack(">bi", 9, len(palettes))
        for index, variant in enumerate(palettes):
            palette += struct.pack(">bi", 10, len(variant))
            palette += b"".join(string("Name" if index == 0 else "id", block) + b"\0"
                                for block in variant)
    blocks = []
    for index, (state, fields) in enumerate(state_fields):
        pos = b"\x09" + name("pos") + struct.pack(">biiii", 3, 3, index, 0, 0)
        state_tag = b"\x03" + name("state") + struct.pack(">i", state)
        nbt = (b"\x0a" + name("nbt") + string("id", "demo:block_entity") + fields + b"\0"
               if fields is not None else b"")
        blocks.append((nbt + state_tag + pos) if nbt_first else (pos + state_tag + nbt))
    blocks = compounds("blocks", *blocks)
    body += blocks + palette if palette_last else palette + blocks
    return gzip.compress(body + b"\0", mtime=0)


def coordinate_list(field, tag_type, fmt, values):
    return (b"\x09" + name(field) + struct.pack(">bi", tag_type, len(values))
            + struct.pack(">" + fmt * len(values), *values))


def template_entity_vectors(integer_type, integer_fmt, entity_rows, *, size=(1, 1, 1), block_pos=(0, 0, 0)):
    body = b"\x0a\0\0" + coordinate_list("size", integer_type, integer_fmt, size)
    body += compounds("palette", string("id", "minecraft:jigsaw"))
    block = coordinate_list("pos", integer_type, integer_fmt, block_pos)
    block += b"\x03" + name("state") + struct.pack(">i", 0)
    block += b"\x0a" + name("nbt") + string("pool", "demo:inn") + b"\0"
    body += compounds("blocks", block) + compounds("entities", *entity_rows)
    return gzip.compress(body + b"\0", mtime=0)


def entity_nbt_fields():
    return (b"\x0a" + name("nbt") + string("id", "demo:entity")
            + string("LootTable", "demo:chests/inn") + b"\0")


def compound_field(field, body):
    return b"\x0a" + name(field) + body + b"\0"


def template_palette_metadata(palette_fields, block_fields=(), entity_fields=()):
    body = b"\x0a\0\0" + coordinate_list("size", 3, "i", (1, 1, 1))
    body += compounds("palette", palette_fields)
    block = coordinate_list("pos", 3, "i", (0, 0, 0)) + b"\x03" + name("state") + struct.pack(">i", 0)
    block += b"".join(compound_field("nbt", fields) for fields in block_fields)
    body += compounds("blocks", block)
    if entity_fields:
        entity = coordinate_list("pos", 6, "d", (0.5, 0.0, 0.5))
        entity += coordinate_list("blockPos", 3, "i", (0, 0, 0))
        entity += b"".join(compound_field("nbt", fields) for fields in entity_fields)
        body += compounds("entities", entity)
    return gzip.compress(body + b"\0", mtime=0)


def template_geometry(size, positions, *, size_last=False):
    body = b"\x0a\0\0"
    size_field = coordinate_list("size", 3, "i", size)
    palette = compounds("palette", string("id", "minecraft:jigsaw"))
    block_rows = []
    for pos in positions:
        row = coordinate_list("pos", 3, "i", pos) + b"\x03" + name("state") + struct.pack(">i", 0)
        row += compound_field("nbt", string("pool", "demo:inn"))
        block_rows.append(row)
    blocks = compounds("blocks", *block_rows)
    body += palette + blocks + size_field if size_last else size_field + palette + blocks
    return gzip.compress(body + b"\0", mtime=0)


def template_block_data(palettes, block_fields, *, palette_last=False, nbt_first=False):
    """Compressed NBT with exact authored or absent IDs and flexible field order."""
    body = b"\x0a\0\0" + coordinate_list("size", 3, "i", (max(len(block_fields), 1), 1, 1))
    if len(palettes) == 1:
        palette = compounds("palette", *(string("id", block) for block in palettes[0]))
    else:
        palette = b"\x09" + name("palettes") + struct.pack(">bi", 9, len(palettes))
        for index, variant in enumerate(palettes):
            palette += struct.pack(">bi", 10, len(variant))
            palette += b"".join(string("Name" if index == 0 else "id", block) + b"\0"
                                for block in variant)
    records = []
    for index, (state, fields) in enumerate(block_fields):
        pos = coordinate_list("pos", 3, "i", (index, 0, 0))
        state_tag = b"\x03" + name("state") + struct.pack(">i", state)
        nbt = compound_field("nbt", fields) if fields is not None else b""
        records.append(nbt + pos + state_tag if nbt_first else pos + state_tag + nbt)
    blocks = compounds("blocks", *records)
    body += blocks + palette if palette_last else palette + blocks
    return gzip.compress(body + b"\0", mtime=0)


def pool(target):
    element = dict(element_type="minecraft:single_pool_element", location=target, projection="rigid",
                   processors="demo:processors")
    return dict(fallback="minecraft:empty", elements=[dict(weight=1, element=element)])


def data():
    return {
        "worldgen/structure_set/town.json": dict(placement=dict(type="minecraft:random_spread", spacing=30,
                                                                separation=8, salt=1),
                                                structures=[dict(weight=1, structure="demo:town")]),
        "worldgen/structure/town.json": dict(type="minecraft:jigsaw", start_pool="demo:square",
                                             step="surface_structures", size=1, biomes="#demo:temperate"),
        "tags/worldgen/biome/temperate.json": dict(values=["minecraft:plains"]),
        "worldgen/template_pool/square.json": pool("demo:square"),
        "worldgen/template_pool/inn.json": pool("demo:inn"),
        "worldgen/processor_list/processors.json": dict(processors=[dict(processor_type="minecraft:nop")]),
        "structures/square.nbt": template("demo:inn"),
        "structure/inn.nbt": template("demo:square", "demo:chests/inn"),
        "loot_tables/chests/inn.json": dict(type="minecraft:chest", pools=[]),
        "structure/unused.nbt": b"unreachable",
    }


def direct_alias(alias, target):
    return dict(type="minecraft:direct", alias=alias, target=target)


def random_alias(alias, *targets):
    return dict(type="minecraft:random", alias=alias,
                targets=[dict(data=target, weight=weight) for target, weight in targets])


def random_group_alias(*groups):
    return dict(type="minecraft:random_group",
                groups=[dict(data=bindings, weight=weight) for bindings, weight in groups])


def direct_alias_data():
    rows = data()
    town = rows["worldgen/structure/town.json"]
    town["start_pool"] = "demo:start_alias"
    town["pool_aliases"] = [
        direct_alias("demo:start_alias", "demo:square"),
        direct_alias("demo:connector", "demo:middle"),
        direct_alias("demo:middle", "demo:target_a"),
    ]
    rows["worldgen/structure/city.json"] = dict(town, pool_aliases=[
        direct_alias("demo:start_alias", "demo:square"),
        direct_alias("demo:connector", "demo:target_b"),
    ])
    town_set = rows["worldgen/structure_set/town.json"]
    rows["worldgen/structure_set/city.json"] = dict(
        town_set, placement=dict(town_set["placement"]),
        structures=[dict(structure="demo:city", weight=1)])
    # The same literal connector appears in a shared template and fallback.
    rows["worldgen/template_pool/square.json"]["fallback"] = "demo:connector"
    rows["structures/square.nbt"] = template("demo:connector")
    for suffix in ("a", "b"):
        rows[f"worldgen/template_pool/target_{suffix}.json"] = pool(f"demo:leaf_{suffix}")
        # A valid jigsaw graph cycle goes back to the aliased start pool.
        rows[f"structure/leaf_{suffix}.nbt"] = template("demo:start_alias")
    return rows
