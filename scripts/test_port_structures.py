"""Structure-set closure through compressed templates, aliases and installed packages."""

import gzip
import hashlib
import json
import struct
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_classfile
import port_structures as structures
from port_jar import Release
from port_test_fixture import require_jdk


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


class TestStructures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._reader_ctx = port_classfile.reuse_registration_process()
        cls._reader_ctx.__enter__()

    @classmethod
    def tearDownClass(cls):
        try:
            cls._reader_ctx.__exit__(None, None, None)
        finally:
            super().tearDownClass()

    def setUp(self):
        require_jdk()
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.enterContext(patch.object(structures, "VANILLA", self.root))
        biome = self.root / "minecraft/worldgen/biome/plains.json"
        biome.parent.mkdir(parents=True)
        biome.write_bytes(b"{}")

    def jar(self, name, rows):
        path = self.root / name
        with zipfile.ZipFile(path, "w") as out:
            for key, value in rows.items():
                out.writestr("data/demo/" + key, value if isinstance(value, bytes) else json.dumps(value))
        return Release(path, normalize=False)

    def test_cycle_loot_and_update_impact(self):
        rows = data()
        release = self.jar("old.jar", rows)
        before, files = structures.inspect(release)
        target = self.root / "staged.zip"
        structures.stage(target, release, before, files)
        with zipfile.ZipFile(target) as archive:
            self.assertEqual(archive.read("data/demo/structure/square.nbt"), rows["structures/square.nbt"])
            self.assertEqual(archive.read("data/demo/structure/inn.nbt"), rows["structure/inn.nbt"])
            self.assertIn("data/demo/loot_table/chests/inn.json", archive.namelist())
            self.assertNotIn("data/demo/structure/unused.nbt", archive.namelist())
        rows["loot_tables/chests/inn.json"]["random_sequence"] = "demo:inn"
        after, _ = structures.inspect(self.jar("new.jar", rows), package=Release(target))
        structures.changes(before, after)
        row, = after["sets"]
        self.assertEqual(row["changed"], ["demo/loot_table/chests/inn.json"])
        self.assertEqual(row["review"], {"demo/loot_table/chests/inn.json": "package differs"})

    def test_builtin_references_and_processor_loot(self):
        rows = data()
        rows["worldgen/processor_list/processors.json"]["processors"] = [
            dict(processor_type="minecraft:rule", rules=[
                dict(input_predicate=dict(predicate_type="minecraft:always_true"), output_state="minecraft:chest",
                     block_entity_modifier=dict(type="minecraft:append_loot", loot_table="demo:extra"))])]
        rows["loot_tables/extra.json"] = dict(pools=[dict(entries=[
            dict(type="minecraft:loot_table", value="demo:missing")],
            conditions=[dict(condition="minecraft:random_chance", chance=0.25)])])
        rows["tags/worldgen/biome/temperate.json"]["values"].append("minecraft:unknown")
        release = self.jar("missing.jar", rows)
        self.assertEqual(structures.inventory(release)["templates"], 3)
        report, _ = structures.inspect(release)
        self.assertIn("minecraft/worldgen/biome/plains.json", report["engine_resources"])
        row, = report["sets"]
        self.assertIn("unavailable engine resource", row["review"]["demo/tags/worldgen/biome/temperate.json"])
        self.assertEqual(row["review"]["demo/loot_table/missing.json"], "missing definition")

    def test_generated_static_template_leaf_is_hashed_and_dynamic_override_wins(self):
        relative = Path("crates/pumpkin-data/src/generated/structure_template.rs")
        raw = (structures.ASSETS.parent / relative).read_bytes()
        asset = self.root / "engine" / relative
        asset.parent.mkdir(parents=True)
        assets = self.root / "engine/assets"
        assets.mkdir()
        member = "minecraft/structure/ruined_portal/portal_1.nbt"
        loc = "minecraft:ruined_portal/portal_1"
        rows = data()
        rows["worldgen/template_pool/square.json"]["elements"].extend(pool(loc)["elements"])
        release = self.jar("static-template-leaf.jar", rows)
        with patch.object(structures, "ASSETS", assets):
            missing, _ = structures.inspect(release)
            self.assertIn("unavailable pinned engine static template registry",
                          missing["sets"][0]["review"]["demo/worldgen/template_pool/square.json"])
            asset.write_bytes(raw)
            names, digest = structures.native_template_registry()
            self.assertIn(loc, names)
            self.assertEqual(digest, hashlib.sha256(raw).hexdigest())
            report, files = structures.inspect(release)
            row, = report["sets"]
            self.assertNotIn("review", row)
            self.assertIn(member, row["engine"])
            self.assertNotIn(member, row["templates"])
            self.assertEqual(report["engine_resources"][member], digest)
            output = self.root / "static-template-leaf.zip"
            structures.stage(output, release, report, files)
            with zipfile.ZipFile(output) as archive:
                self.assertNotIn("data/" + member, archive.namelist())
                self.assertEqual(archive.read("data/demo/structure/square.nbt"),
                                 rows["structures/square.nbt"])
            asset.write_bytes(raw.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
            windows_report, windows_files = structures.inspect(release)
            self.assertNotIn("review", windows_report["sets"][0])
            self.assertEqual(windows_report["engine_resources"][member],
                             hashlib.sha256(asset.read_bytes()).hexdigest())
            windows_dest = self.root / "static-template-crlf.zip"
            structures.stage(windows_dest, release, windows_report, windows_files)
            asset.write_bytes(raw + b"\n")
            drift = self.root / "static-template-drift.zip"
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(drift, release, report, files)
            self.assertFalse(drift.exists())

            marker = b'"minecraft:ruined_portal/portal_1",'
            self.assertIn(marker, raw)
            for mutated in (raw.replace(marker, b'"minecraft:ruined_portal/portal_10",', 1),
                            raw.replace(b".map(|i| &TEMPLATES[i])",
                                        b".map(|i| &TEMPLATES[0])", 1),
                            raw.replace(b"    StaticStructureTemplate {",
                                        b"    UnknownStructureTemplate {", 1),
                            raw.replace(b'static PACKED_BLOCKS : & [u8] = b"',
                                        b'static PACKED_BLOCKS : & [u8] = include_bytes!("', 1)):
                asset.write_bytes(mutated)
                invalid, _ = structures.inspect(release)
                self.assertIn("invalid pinned engine static template registry",
                              invalid["sets"][0]["review"]["demo/worldgen/template_pool/square.json"])
            asset.write_bytes(raw)
            rows["worldgen/template_pool/square.json"]["elements"][-1]["element"]["location"] += "_unknown"
            unknown, _ = structures.inspect(self.jar("unknown-static-template.jar", rows))
            self.assertIn("unavailable engine resource",
                          unknown["sets"][0]["review"]["demo/worldgen/template_pool/square.json"])
            rows["worldgen/template_pool/square.json"]["elements"][-1]["element"]["location"] = loc
            port = self.root / "static-template-port"
            for path, (_, data_bytes) in release.data.items():
                dest = port / "resources/data" / path
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data_bytes)
            for local_member in (member, member.replace("/structure/", "/structures/", 1)):
                local_template = port / "resources/data" / local_member
                local_template.parent.mkdir(parents=True, exist_ok=True)
                local_template.write_bytes(template("demo:inn"))
                local, local_files = structures.inspect(release, port=port)
                self.assertIn("local template absent from verified release",
                              local["sets"][0]["review"]["demo/worldgen/template_pool/square.json"])
                self.assertNotIn(member, local["sets"][0]["engine"])
                rejected = self.root / "local-only-template.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(rejected, release, local, local_files)
                self.assertFalse(rejected.exists())
                local_template.unlink()
            restored, _ = structures.inspect(release, port=port)
            self.assertNotIn("review", restored["sets"][0])
            self.assertIn(member, restored["sets"][0]["engine"])

            # A present exact authored template must be traversed and staged,
            # even when the pinned native registry has the same key.
            override_path = self.root / "dynamic-template-override.jar"
            override = template("demo:inn")
            with zipfile.ZipFile(override_path, "w") as archive:
                for path, value in rows.items():
                    archive.writestr("data/demo/" + path, value if isinstance(value, bytes) else json.dumps(value))
                archive.writestr("data/" + member, override)
            replacement = Release(override_path, normalize=False)
            replaced, files = structures.inspect(replacement)
            row, = replaced["sets"]
            self.assertNotIn("review", row)
            self.assertIn(member, row["templates"])
            self.assertNotIn(member, row["engine"])
            output = self.root / "dynamic-template-replacement.zip"
            structures.stage(output, replacement, replaced, files)
            with zipfile.ZipFile(output) as archive:
                self.assertEqual(archive.read("data/" + member), override)
            # The malformed override cannot quietly fall back to compiled data.
            with zipfile.ZipFile(override_path, "w") as archive:
                for path, value in rows.items():
                    archive.writestr("data/demo/" + path, value if isinstance(value, bytes) else json.dumps(value))
                archive.writestr("data/" + member, b"invalid NBT")
            broken, files = structures.inspect(Release(override_path, normalize=False))
            row, = broken["sets"]
            self.assertIn(member, row["review"])
            self.assertNotIn(member, row["engine"])
            output = self.root / "broken-dynamic-template.zip"
            with self.assertRaisesRegex(ValueError, "unresolved"):
                structures.stage(output, Release(override_path, normalize=False), broken, files)
            self.assertFalse(output.exists())

    def test_generated_static_biomes_and_tags_are_exact_optional_and_required_leaves(self):
        biome_rel = Path("crates/pumpkin-data/src/generated/biome.rs")
        tag_rel = Path("crates/pumpkin-data/src/generated/tag.rs")
        biome_bytes = (structures.ASSETS.parent / biome_rel).read_bytes()
        tag_bytes = (structures.ASSETS.parent / tag_rel).read_bytes()
        loader_rel = Path("crates/pumpkin-world/src/generation/worldgen_overrides.rs")
        loader_bytes = (structures.ASSETS.parent / loader_rel).read_bytes()
        fake = self.root / "engine"
        assets = fake / "assets"
        assets.mkdir(parents=True)
        biome_source, tag_source = fake / biome_rel, fake / tag_rel
        biome_source.parent.mkdir(parents=True)
        biome_source.write_bytes(biome_bytes)
        tag_source.write_bytes(tag_bytes)
        loader_source = fake / loader_rel
        loader_source.parent.mkdir(parents=True)
        loader_source.write_bytes(loader_bytes)
        # Unlike a raw data dump, a tracked generated engine does not need
        # standalone Minecraft biome files in assets/datapack.
        (self.root / "minecraft/worldgen/biome/plains.json").unlink()
        rows = data()
        members = [
            "minecraft:plains", "#minecraft:has_structure/ruined_portal_standard",
            dict(id="minecraft:desert", required=False),
            dict(id="#c:is_floral", required=False),
            dict(id="minecraft:not_a_biome", required=False),
            dict(id="#c:not_a_biome_tag", required=False),
            dict(id="demo:absent", required=False),
        ]
        rows["tags/worldgen/biome/temperate.json"]["values"] = members
        release = self.jar("generated-biomes.jar", rows)
        plains = "minecraft/worldgen/biome/plains.json"
        desert = "minecraft/worldgen/biome/desert.json"
        portal = "minecraft/tags/worldgen/biome/has_structure/ruined_portal_standard.json"
        floral = "c/tags/worldgen/biome/is_floral.json"
        with patch.object(structures, "ASSETS", assets):
            biomes = structures.native_biome_registry()
            tags, tag_digest = structures.native_biome_tag_registry(biomes)
            self.assertIn("minecraft:plains", biomes[0])
            self.assertIn("minecraft:desert", biomes[0])
            self.assertIn("minecraft:has_structure/ruined_portal_standard", tags)
            self.assertIn("c:is_floral", tags)
            report, files = structures.inspect(release)
            row, = report["sets"]
            self.assertNotIn("review", row)
            self.assertEqual(set(row["engine"]), {plains, desert, portal, floral})
            provenance = hashlib.sha256(biome_bytes).digest() + hashlib.sha256(loader_bytes).digest()
            for path in (plains, desert):
                self.assertEqual(report["engine_resources"][path], hashlib.sha256(provenance).hexdigest())
            for path in (portal, floral):
                self.assertEqual(report["engine_resources"][path], tag_digest)
            dest = self.root / "generated-biomes.zip"
            structures.stage(dest, release, report, files)
            with zipfile.ZipFile(dest) as archive:
                self.assertTrue(all("data/" + path not in archive.namelist()
                                    for path in row["engine"]))
            # Actual generated lookup grammar is line-ending independent,
            # while the receipt still binds exact source bytes.
            pinned_sources = ((biome_source, biome_bytes), (tag_source, tag_bytes),
                              (loader_source, loader_bytes))
            for source, original in pinned_sources:
                source.write_bytes(original.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
            crlf, crlf_files = structures.inspect(release)
            self.assertNotIn("review", crlf["sets"][0])
            self.assertEqual(set(crlf["sets"][0]["engine"]), {plains, desert, portal, floral})
            structures.stage(self.root / "generated-biomes-crlf.zip", release, crlf, crlf_files)
            for source, original in pinned_sources:
                source.write_bytes(original)
            # Each generated data file belongs to the typed tag receipt.
            for source, original in pinned_sources:
                source.write_bytes(original + b"\n")
                dest = self.root / ("changed-" + source.name + ".zip")
                with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                    structures.stage(dest, release, report, files)
                self.assertFalse(dest.exists())
                source.write_bytes(original)

            # A present authored override is traversed, not replaced by a
            # generated tag even when it is also a known native tag.
            override = json.dumps(dict(values=["minecraft:plains"])).encode()
            override_path = self.root / "overridden-generated-tag.jar"
            with zipfile.ZipFile(override_path, "w") as archive:
                for path, value in rows.items():
                    archive.writestr("data/demo/" + path, value if isinstance(value, bytes) else json.dumps(value))
                archive.writestr("data/" + floral, override)
            replacement = Release(override_path, normalize=False)
            replaced, files = structures.inspect(replacement)
            row, = replaced["sets"]
            self.assertNotIn("review", row)
            self.assertIn(floral, row["resources"])
            self.assertNotIn(floral, row["engine"])
            dest = self.root / "authored-generated-tag.zip"
            structures.stage(dest, replacement, replaced, files)
            with zipfile.ZipFile(dest) as archive:
                self.assertEqual(archive.read("data/" + floral), override)

            # Optional known source override missing from --port is review,
            # not permission to substitute its generated default.
            port = self.root / "generated-biome-port"
            for path, (_, data_bytes) in replacement.data.items():
                if path == floral:
                    continue
                local = port / "resources/data" / path
                local.parent.mkdir(parents=True, exist_ok=True)
                local.write_bytes(data_bytes)
            omitted, _ = structures.inspect(replacement, port=port)
            row, = omitted["sets"]
            self.assertEqual(row["review"][floral], "missing definition")
            self.assertNotIn(floral, row["engine"])
            local = port / "resources/data" / floral
            local.parent.mkdir(parents=True, exist_ok=True)
            local.write_bytes(override)
            restored, _ = structures.inspect(replacement, port=port)
            self.assertNotIn("review", restored["sets"][0])
            self.assertIn(floral, restored["sets"][0]["resources"])

            members.append("#minecraft:not_a_biome_tag")
            unknown, _ = structures.inspect(self.jar("required-unknown-generated-tag.jar", rows))
            self.assertIn("unavailable engine resource",
                          unknown["sets"][0]["review"]["demo/tags/worldgen/biome/temperate.json"])
            members.pop()
            # A changed lookup or internally inconsistent ID table cannot
            # attest even the optional generated membership.
            self.assertIn(b".map(|idx| Self::ALL[idx])", biome_bytes)
            biome_source.write_bytes(biome_bytes.replace(
                b".map(|idx| Self::ALL[idx])", b".map(|idx| Self::ALL[0])", 1))
            invalid, _ = structures.inspect(release)
            self.assertIn("invalid pinned engine static biome registry",
                          invalid["sets"][0]["review"]["demo/tags/worldgen/biome/temperate.json"])
            biome_source.write_bytes(biome_bytes)
            self.assertIn(b"Biome::from_name(entry)", loader_bytes)
            loader_source.write_bytes(loader_bytes.replace(b"Biome::from_name(entry)",
                                                            b'Biome::from_name("plains")', 1))
            invalid, _ = structures.inspect(release)
            self.assertIn("invalid pinned engine static biome fallback",
                          invalid["sets"][0]["review"]["demo/tags/worldgen/biome/temperate.json"])
            loader_source.write_bytes(loader_bytes)
            self.assertIn(b"biome_ids(&structure.biomes)", loader_bytes)
            loader_source.write_bytes(loader_bytes.replace(
                b"biome_ids(&structure.biomes)", b"biome_ids(&HolderSetJson::Many(Vec::new()))", 1))
            invalid, _ = structures.inspect(release)
            self.assertIn("invalid pinned engine static biome fallback",
                          invalid["sets"][0]["review"]["demo/tags/worldgen/biome/temperate.json"])
            loader_source.write_bytes(loader_bytes)
            self.assertIn(b"RegistryKey::WorldgenBiome => &WORLDGENBIOME_TAGS,", tag_bytes)
            tag_source.write_bytes(tag_bytes.replace(
                b"RegistryKey::WorldgenBiome => &WORLDGENBIOME_TAGS,",
                b"RegistryKey::WorldgenBiome => &WORLDGENSTRUCTURE_TAGS,", 1))
            invalid, _ = structures.inspect(release)
            self.assertIn("invalid pinned engine static biome tag registry",
                          invalid["sets"][0]["review"]["demo/tags/worldgen/biome/temperate.json"])
            tag_source.write_bytes(tag_bytes)
            marker = b"pub const MINECRAFT_HAS_STRUCTURE_RUINED_PORTAL_STANDARD: Tag = ("
            offset = tag_bytes.index(marker)
            end = tag_bytes.index(b"pub const ", offset + len(marker))
            definition = tag_bytes[offset:end]
            self.assertIn(b"3u16, 4u16", definition)
            tag_source.write_bytes(tag_bytes[:offset] + definition.replace(
                b"3u16, 4u16", b"2u16, 4u16", 1) + tag_bytes[end:])
            invalid, _ = structures.inspect(release)
            self.assertIn("invalid pinned engine static biome tag registry",
                          invalid["sets"][0]["review"]["demo/tags/worldgen/biome/temperate.json"])
            tag_source.write_bytes(tag_bytes)

    def test_minecraft_update_and_shared_dependency_reassignment(self):
        rows = data()
        rows["worldgen/structure_set/second.json"] = dict(
            rows["worldgen/structure_set/town.json"], structures=[dict(structure="demo:second", weight=1)])
        rows["worldgen/structure/second.json"] = dict(rows["worldgen/structure/town.json"], biomes="minecraft:desert")
        desert = self.root / "minecraft/worldgen/biome/desert.json"
        desert.write_bytes(b"{}")
        before, _ = structures.inspect(self.jar("old.jar", rows))
        saved = self.root / "report.json"
        saved.write_text(json.dumps(before), encoding="utf-8")
        desert.write_bytes(b'{"changed":true}')
        rows["worldgen/structure/second.json"]["biomes"] = ["minecraft:desert", "#demo:temperate"]
        after, _ = structures.inspect(self.jar("new.jar", rows))
        structures.changes(structures.snapshot(saved), after)
        second, town = after["sets"]
        self.assertIn("demo/tags/worldgen/biome/temperate.json", second["changed"])
        self.assertEqual(second["engine_changed"], [
            "minecraft/worldgen/biome/desert.json", "minecraft/worldgen/biome/plains.json"])
        self.assertEqual(town["changed"], [])
        self.assertEqual(town["engine_changed"], [])

    def test_structure_exclusions_follow_literal_lists_and_keep_engine_leaves_hashed(self):
        rows = data()
        town = "demo/worldgen/structure_set/town.json"
        root = rows["worldgen/structure_set/town.json"]
        for name in ("other", "third"):
            rows[f"worldgen/structure_set/{name}.json"] = dict(
                root, placement=dict(root["placement"]))
        root["placement"]["exclusion_zone"] = dict(
            other_set=["demo:other", "demo:third", "minecraft:villages"], chunk_count=4)
        engine = self.root / "minecraft/worldgen/structure_set/villages.json"
        engine.parent.mkdir(parents=True)
        engine.write_bytes(b"{}")
        release = self.jar("excluded.jar", rows)
        report, files = structures.inspect(release, patterns=(town,))
        row, = report["sets"]
        self.assertNotIn("review", row)
        for name in ("other", "third"):
            self.assertIn(f"demo/worldgen/structure_set/{name}.json", row["resources"])
        self.assertIn("minecraft/worldgen/structure_set/villages.json", row["engine"])
        self.assertIn("minecraft/worldgen/structure_set/villages.json", report["engine_resources"])
        output = self.root / "excluded.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(json.loads(archive.read("data/" + town))["placement"]["exclusion_zone"],
                             root["placement"]["exclusion_zone"])

    def test_structure_exclusion_radius_has_bounded_native_work_admission(self):
        town = "demo/worldgen/structure_set/town.json"
        engine = self.root / "minecraft/worldgen/structure_set/villages.json"
        engine.parent.mkdir(parents=True)
        engine.write_bytes(b"{}")
        # Retain zero as the existing native same-chunk tolerance and exercise
        # the established ordinary radius and exact conservative review edge.
        for radius in (0, 4, 16):
            with self.subTest(radius=radius):
                rows = data()
                zone = dict(other_set="minecraft:villages", chunk_count=radius)
                rows["worldgen/structure_set/town.json"]["placement"]["exclusion_zone"] = zone
                release = self.jar(f"bounded-exclusion-{radius}.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertIn("minecraft/worldgen/structure_set/villages.json", row["engine"])
                output = self.root / f"bounded-exclusion-{radius}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    raw = archive.read("data/" + town)
                    self.assertEqual(raw, release.data[town][1])
                    self.assertEqual(json.loads(raw)["placement"]["exclusion_zone"], zone)

        invalid = [
            (-1, "negative structure exclusion radius"),
            *[(value, "invalid structure exclusion radius")
              for value in (None, True, False, 1.5, "4", structures.MAX_NATIVE_I32 + 1)],
            *[(value, "review structure exclusion radius above bounded admission")
              for value in (17, 1 << 20,
                            structures.MAX_NATIVE_I32)],
        ]
        for index, (radius, diagnostic) in enumerate(invalid):
            with self.subTest(radius=radius):
                rows = data()
                rows["worldgen/structure_set/town.json"]["placement"]["exclusion_zone"] = dict(
                    other_set="minecraft:villages", chunk_count=radius)
                release = self.jar(f"invalid-exclusion-{index}.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(diagnostic, row["review"][town])
                output = self.root / f"blocked-exclusion-{index}.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_structure_exclusion_selectors_have_bounded_distinct_admission(self):
        town = "demo/worldgen/structure_set/town.json"
        engine_path = "minecraft/worldgen/structure_set/villages.json"
        engine = self.root / engine_path
        engine.parent.mkdir(parents=True)
        engine.write_bytes(b"{}")
        local_names = [f"demo:other_{index}" for index in range(16)]
        distinct = ["villages", *reversed(local_names)]

        def fixture(other):
            rows = data()
            root = rows["worldgen/structure_set/town.json"]
            for name in local_names:
                rows[f"worldgen/structure_set/{name.split(':')[1]}.json"] = dict(
                    root, placement=dict(root["placement"]))
            root["placement"]["exclusion_zone"] = dict(other_set=other, chunk_count=4)
            return rows

        # Preserve scalar, empty list, ordered literal list and its opaque
        # engine leaf. The importer must not rewrite accepted selectors.
        accepted = ("villages", "minecraft:villages", [], ["villages"], distinct[:16])
        for index, other in enumerate(accepted):
            with self.subTest(other=other):
                release = self.jar(f"distinct-exclusion-{index}.jar", fixture(other))
                report, files = structures.inspect(release, patterns=(town,))
                row, = report["sets"]
                self.assertNotIn("review", row)
                names = other if isinstance(other, list) else [other]
                for name in names:
                    if name in ("villages", "minecraft:villages"):
                        self.assertIn(engine_path, row["engine"])
                        self.assertEqual(report["engine_resources"][engine_path], hashlib.sha256(b"{}").hexdigest())
                    else:
                        self.assertIn(structures.resource(structures.SET, name), row["resources"])
                output = self.root / f"distinct-exclusion-{index}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    raw = archive.read("data/" + town)
                    self.assertEqual(raw, release.data[town][1])
                    self.assertEqual(json.loads(raw)["placement"]["exclusion_zone"]["other_set"], other)

        refused = [
            (distinct, "review structure exclusion selectors above bounded admission"),
            (["demo:other_0", "demo:other_0"], "review duplicate structure exclusion selector"),
            (["villages", "minecraft:villages"], "review duplicate structure exclusion selector"),
            (["minecraft:villages", "villages"], "review duplicate structure exclusion selector"),
            ([None], "invalid structure reference"),
            (["#demo:unknown"], "review structure-set exclusion tag"),
        ]
        for index, (other, diagnostic) in enumerate(refused):
            with self.subTest(other=other):
                release = self.jar(f"refused-exclusion-{index}.jar", fixture(other))
                report, files = structures.inspect(release, patterns=(town,))
                row, = report["sets"]
                self.assertIn(diagnostic, row["review"][town])
                output = self.root / f"blocked-selectors-{index}.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_local_structure_exclusion_cycles_block_dependent_sets_and_staging(self):
        rows = data()
        town = "demo/worldgen/structure_set/town.json"
        root = rows["worldgen/structure_set/town.json"]
        for name in ("other", "upstream"):
            rows[f"worldgen/structure_set/{name}.json"] = dict(
                root, placement=dict(root["placement"]))
        root["placement"]["exclusion_zone"] = dict(other_set=["demo:other"], chunk_count=4)
        rows["worldgen/structure_set/other.json"]["placement"]["exclusion_zone"] = dict(
            other_set="demo:town", chunk_count=4)
        rows["worldgen/structure_set/upstream.json"]["placement"]["exclusion_zone"] = dict(
            other_set="demo:town", chunk_count=4)
        release = self.jar("cycle.jar", rows)
        report, files = structures.inspect(release, patterns=("demo/worldgen/structure_set/upstream.json",))
        row, = report["sets"]
        self.assertEqual(set(row["review"]), {town, "demo/worldgen/structure_set/other.json",
                                               "demo/worldgen/structure_set/upstream.json"})
        self.assertTrue(all("cyclic local structure-set" in problem for problem in row["review"].values()))
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "blocked-cycle.zip", release, report, files)
        self.assertEqual(structures.cyclic_exclusions({town: {town: structures.SET}}), {town})

    def test_known_local_exclusion_depth_bounds_longest_path_and_preserves_opaque_tail(self):
        engine = self.root / "minecraft/worldgen/structure_set/villages.json"
        engine.parent.mkdir(parents=True)
        engine.write_bytes(b"{}")
        limit = structures.MAX_LOCAL_EXCLUSION_DEPTH
        self.assertEqual(limit, 32)

        def member(index):
            return f"worldgen/structure_set/chain_{index}.json"

        def path(index):
            return "demo/" + member(index)

        def fixture(depth, *, shared=False):
            rows = data()
            root = rows["worldgen/structure_set/town.json"]
            for index in range(depth + 1):
                target = f"demo:chain_{index + 1}" if index < depth else "minecraft:villages"
                if shared and index == 0:
                    target = ["demo:chain_1", "demo:chain_2"]
                rows[member(index)] = dict(root, placement=dict(
                    root["placement"], spacing=1, separation=0, frequency=1.0,
                    exclusion_zone=dict(other_set=target, chunk_count=0)))
            return rows

        for depth, shared in ((1, False), (limit, False), (limit, True)):
            with self.subTest(depth=depth, shared=shared):
                rows = fixture(depth, shared=shared)
                release = self.jar("local-exclusion-depth.jar", rows)
                report, files = structures.inspect(release, patterns=(path(0),))
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertIn("minecraft/worldgen/structure_set/villages.json", row["engine"])
                output = self.root / f"local-exclusion-depth-{depth}-{shared}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    for index in range(depth + 1):
                        self.assertEqual(archive.read("data/" + path(index)),
                                         json.dumps(rows[member(index)]).encode())

        output = self.root / "blocked-local-exclusion-depth.zip"
        diagnostic = "local structure-set exclusion depth above bounded admission"
        for depth in (limit + 1, 70):
            with self.subTest(depth=depth):
                rows = fixture(depth)
                release = self.jar("deep-local-exclusion.jar", rows)
                report, files = structures.inspect(release, patterns=(path(0),))
                row, = report["sets"]
                self.assertIn(diagnostic, row["review"][path(0)])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

                # The shared downstream suffix is still a legal independent
                # selection: only its own longest known-local path matters.
                tail = depth - limit
                report, files = structures.inspect(release, patterns=(path(tail),))
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertNotIn(path(0), row["resources"])
                tail_output = self.root / f"local-exclusion-tail-{depth}.zip"
                structures.stage(tail_output, release, report, files)
                with zipfile.ZipFile(tail_output) as archive:
                    self.assertEqual(archive.read("data/" + path(tail)),
                                     json.dumps(rows[member(tail)]).encode())

        rows = fixture(limit + 1)
        rows[member(limit + 1)]["placement"]["exclusion_zone"] = dict(
            other_set="demo:chain_0", chunk_count=0)
        release = self.jar("deep-local-exclusion-cycle.jar", rows)
        report, files = structures.inspect(release, patterns=(path(0),))
        row, = report["sets"]
        self.assertIn("cyclic local structure-set", row["review"][path(0)])
        self.assertNotIn(diagnostic, row["review"][path(0)])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_structure_exclusion_tags_remain_unresolved(self):
        rows = data()
        town = "demo/worldgen/structure_set/town.json"
        rows["worldgen/structure_set/town.json"]["placement"]["exclusion_zone"] = dict(
            other_set=["#demo:unknown"], chunk_count=4)
        release = self.jar("tag-exclusion.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("review structure-set exclusion tag", row["review"][town])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "blocked-tag.zip", release, report, files)

    def test_structure_set_accepts_large_explicit_weights_at_rng_limit(self):
        rows = data()
        rows["worldgen/structure/second.json"] = dict(rows["worldgen/structure/town.json"])
        entries = rows["worldgen/structure_set/town.json"]["structures"]
        entries[0]["weight"] = 151
        entries.append(dict(structure="demo:second", weight=structures.MAX_SET_WEIGHT - 151))
        release = self.jar("wide-weights.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertIn("demo/worldgen/structure/second.json", row["resources"])
        path = self.root / "wide-weights.zip"
        structures.stage(path, release, report, files)
        with zipfile.ZipFile(path) as archive:
            staged = json.loads(archive.read("data/demo/worldgen/structure_set/town.json"))
            self.assertEqual(staged["structures"], entries)

        entries[1]["weight"] += 1
        overflow = self.jar("overflow-weights.jar", rows)
        blocked, files = structures.inspect(overflow)
        row, = blocked["sets"]
        self.assertIn("total weight", row["review"]["demo/worldgen/structure_set/town.json"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "blocked-weights.zip", overflow, blocked, files)

    def test_structure_set_requires_explicit_positive_integer_weight(self):
        template = data()["worldgen/structure_set/town.json"]
        invalid = [dict(structure="demo:town")]
        invalid += [dict(structure="demo:town", weight=value)
                    for value in (None, 0, -1, True, 1.5, "1", structures.MAX_SET_WEIGHT + 1)]
        for entry in invalid:
            with self.subTest(entry=entry), self.assertRaisesRegex(ValueError, "invalid weight"):
                value = dict(template, structures=[entry])
                list(structures.children(structures.SET, value, known_optional=lambda *_: False))

    def test_random_spread_parameters_require_positive_native_divisor_and_bound(self):
        town = "demo/worldgen/structure_set/town.json"
        maximum = structures.MAX_NATIVE_I32
        limit = structures.MAX_LOCATE_RANDOM_SPREAD_SPACING
        for spacing, separation in ((1, 0), (30, 8), (limit, 0), (limit, limit - 1)):
            with self.subTest(spacing=spacing, separation=separation):
                rows = data()
                placement = rows["worldgen/structure_set/town.json"]["placement"]
                placement.update(spacing=spacing, separation=separation)
                release = self.jar("valid-spacing.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                output = self.root / "valid-spacing.zip"
                output.unlink(missing_ok=True)
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    raw = archive.read("data/" + town)
                    self.assertEqual(json.loads(raw)["placement"], placement)
                    self.assertEqual(raw, json.dumps(rows["worldgen/structure_set/town.json"]).encode())

        invalid = [
            (dict(spacing=0, separation=-1), "spacing"),
            (dict(spacing=-1, separation=-2), "spacing"),
            (dict(spacing=30, separation=-1), "separation"),
            (dict(spacing=maximum, separation=-maximum - 1), "separation"),
            (dict(spacing=1, separation=1), "separation"),
            (dict(spacing=1, separation=2), "separation"),
            (dict(spacing=maximum + 1, separation=0), "spacing"),
            (dict(separation=0), "spacing"),
            (dict(spacing=30), "separation"),
        ]
        invalid += [(dict(spacing=value, separation=0), "spacing")
                    for value in (None, True, 1.5, "30")]
        invalid += [(dict(spacing=30, separation=value), "separation")
                    for value in (None, False, 1.5, "8", maximum + 1)]
        for placement_values, field in invalid:
            with self.subTest(placement=placement_values):
                rows = data()
                placement = rows["worldgen/structure_set/town.json"]["placement"]
                del placement["spacing"], placement["separation"]
                placement.update(placement_values)
                release = self.jar("invalid-spacing.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("invalid random-spread " + field, row["review"][town])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "blocked-spacing.zip", release, report, files)

    def test_random_spread_spacing_requires_review_above_locator_arithmetic_bound(self):
        minimum, maximum = -(1 << 31), (1 << 31) - 1
        radius, chunk_limit = 100, 1 << 27
        limit = structures.MAX_LOCATE_RANDOM_SPREAD_SPACING
        self.assertEqual(limit, 19_933_325)
        # Bound the entire signed multiplication/addition envelope, not
        # just the typical world coordinate or one random draw.
        self.assertGreaterEqual(-chunk_limit - (radius + 1) * limit + 1, minimum)
        self.assertLessEqual(chunk_limit + (radius + 1) * limit - 2, maximum)
        for origin in (minimum, -1, 0, maximum):
            chunk = origin >> 4
            region = chunk // limit
            for offset in (-radius, 0, radius):
                base = (region + offset) * limit
                for draw in (0, limit - 1):
                    self.assertGreaterEqual(base, minimum)
                    self.assertLessEqual(base, maximum)
                    self.assertGreaterEqual(base + draw, minimum)
                    self.assertLessEqual(base + draw, maximum)
        # The conservative envelope no longer covers limit+1; this is
        # not a claim that the next spacing necessarily overflows.
        self.assertLess(-chunk_limit - (radius + 1) * (limit + 1) + 1, minimum)
        self.assertGreater(chunk_limit + (radius + 1) * (limit + 1) - 2, maximum)
        # Previously admitted maximum spacing with separation=max-1
        # has draw bound one. With no start found in earlier rings, both
        # signed radius-two region products overflow even with draw zero.
        for region in (-1, 0, 1):
            self.assertGreaterEqual(region * maximum, minimum)
            self.assertLessEqual(region * maximum, maximum)
        self.assertLess(-2 * maximum, minimum)
        self.assertGreater(2 * maximum, maximum)

        town = "demo/worldgen/structure_set/town.json"
        output = self.root / "blocked-locator-spacing.zip"
        for spacing, separation in ((limit + 1, 0), (maximum, 0), (maximum, maximum - 1)):
            with self.subTest(spacing=spacing, separation=separation):
                rows = data()
                rows["worldgen/structure_set/town.json"]["placement"].update(
                    spacing=spacing, separation=separation, frequency=0.0)
                release = self.jar("locator-spacing-overflow.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("random-spread spacing above bounded locator admission",
                              row["review"][town])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_direct_alias_closures_keep_shared_templates_contextual(self):
        rows = direct_alias_data()
        town = "demo/worldgen/structure_set/town.json"
        city = "demo/worldgen/structure_set/city.json"
        shared = "demo/structure/square.nbt"
        external = "minecraft/worldgen/template_pool/alias_fixture.json"
        builtin = self.root / external
        builtin.parent.mkdir(parents=True)
        builtin.write_bytes(b"{}")
        # Even an unused declared terminal target must be captured, because
        # a hashed engine pool could contain a connector we do not inspect.
        rows["worldgen/structure/town.json"]["pool_aliases"].append(
            direct_alias("unused", "minecraft:alias_fixture"))
        release = self.jar("direct-alias.jar", rows)
        with patch.object(structures, "read_templates", wraps=structures.read_templates) as reader:
            report, files = structures.inspect(release)
        by_root = {row["root"]: row for row in report["sets"]}
        for root, suffix, other in ((town, "a", "b"), (city, "b", "a")):
            row = by_root[root]
            self.assertNotIn("review", row)
            self.assertIn(shared, row["templates"])
            self.assertIn(f"demo/structure/leaf_{suffix}.nbt", row["templates"])
            self.assertNotIn(f"demo/structure/leaf_{other}.nbt", row["templates"])
            self.assertIn(f"demo/worldgen/template_pool/target_{suffix}.json", row["resources"])
            self.assertNotIn(f"demo/worldgen/template_pool/target_{other}.json", row["resources"])
            self.assertNotIn("demo/worldgen/template_pool/connector.json", row["resources"])
        reads = [target for call in reader.call_args_list for target in call.args[3]]
        self.assertEqual(reads.count(shared), 1)
        self.assertIn(external, by_root[town]["engine"])
        self.assertNotIn(external, by_root[city]["engine"])
        output = self.root / "direct-alias.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertNotIn("data/" + external, archive.namelist())
            for suffix in ("a", "b"):
                self.assertIn(f"data/demo/structure/leaf_{suffix}.nbt", archive.namelist())
            staged = json.loads(archive.read("data/demo/worldgen/structure/town.json"))
            self.assertEqual(staged["pool_aliases"], rows["worldgen/structure/town.json"]["pool_aliases"])

        # A set with two differently mapped structures needs both actual
        # target trees, while still parsing each raw template once.
        rows["worldgen/structure_set/town.json"]["structures"].append(
            dict(structure="demo:city", weight=1))
        release = self.jar("alias-combined.jar", rows)
        report, _ = structures.inspect(release, patterns=(town,))
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertIn("demo/structure/leaf_a.nbt", row["templates"])
        self.assertIn("demo/structure/leaf_b.nbt", row["templates"])

    def test_direct_alias_does_not_resolve_another_structures_unmapped_connector(self):
        rows = direct_alias_data()
        town = "demo/worldgen/structure_set/town.json"
        plain = "demo/worldgen/structure_set/plain.json"
        base = rows["worldgen/structure/town.json"]
        rows["worldgen/structure/plain.json"] = dict(
            type=base["type"], start_pool="demo:square", biomes=base["biomes"],
            step=base["step"], size=base["size"])
        rows["worldgen/structure_set/plain.json"] = dict(
            rows["worldgen/structure_set/town.json"],
            structures=[dict(structure="demo:plain", weight=1)])
        release = self.jar("unmapped-alias.jar", rows)
        report, files = structures.inspect(release, patterns=(town, plain))
        by_root = {row["root"]: row for row in report["sets"]}
        self.assertNotIn("review", by_root[town])
        self.assertEqual(by_root[plain]["review"]["demo/worldgen/template_pool/connector.json"],
                         "missing definition")
        self.assertNotIn("demo/structure/leaf_a.nbt", by_root[plain]["templates"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "blocked-alias.zip", release, report, files)

    def test_pool_alias_refuses_cycles_duplicate_spellings_and_invalid_bindings(self):
        root = "demo/worldgen/structure/town.json"
        cases = [
            ([direct_alias("demo:a", "demo:a")], "cyclic selected pool alias"),
            ([direct_alias("demo:a", "demo:b"), direct_alias("demo:b", "demo:a")],
             "cyclic selected pool alias"),
            ([direct_alias("alias", "demo:a"), direct_alias("minecraft:alias", "demo:b")],
             "duplicate selected pool alias"),
            ([dict(type="minecraft:random", alias="demo:a", targets=[])], "empty weighted pool alias choices"),
            ([dict(type="minecraft:random_group", groups=[])], "empty weighted pool alias choices"),
            ([dict(type="minecraft:direct", alias="demo:a")], "invalid direct pool alias binding"),
            ([direct_alias("demo:a", "bad id")], "invalid pool alias ID"),
            (None, "expected a list"),
        ]
        for aliases, message in cases:
            with self.subTest(aliases=aliases):
                rows = data()
                rows["worldgen/structure/town.json"]["pool_aliases"] = aliases
                release = self.jar("bad-alias.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][root])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-alias.zip", release, report, files)

    def test_direct_alias_terminal_targets_and_context_budget_fail_closed(self):
        rows = data()
        rows["worldgen/structure/town.json"]["pool_aliases"] = [
            direct_alias("demo:unused", "demo:missing")]
        release = self.jar("missing-alias-target.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertEqual(row["review"]["demo/worldgen/template_pool/missing.json"], "missing definition")
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "missing-target.zip", release, report, files)

        release = self.jar("context-budget.jar", direct_alias_data())
        with patch.object(structures, "MAX_ALIAS_CONTEXT_NODES", 1):
            report, files = structures.inspect(release)
        self.assertTrue(any("pool alias closure exceeds context limit" in message
                            for row in report["sets"] for message in row["review"].values()))
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "context-limit.zip", release, report, files)

    def test_weighted_alias_contexts_keep_group_choices_correlated_and_stage_union(self):
        rows = direct_alias_data()
        root = "demo/worldgen/structure_set/town.json"
        structure = rows["worldgen/structure/town.json"]
        structure["pool_aliases"] = [
            direct_alias("demo:start_alias", "demo:square"),
            random_group_alias(
                ([direct_alias("demo:connector", "demo:target_a"),
                  direct_alias("demo:side", "demo:side_a")], 1),
                ([direct_alias("demo:connector", "demo:target_b"),
                  direct_alias("demo:side", "demo:side_b")], 2)),
            random_alias("demo:bonus", ("demo:bonus_a", 1), ("demo:bonus_b", 3)),
        ]
        contexts = [dict(mapping) for mapping in structures.pool_alias_contexts(structure)]
        actual = {(mapping["demo:connector"], mapping["demo:side"], mapping["demo:bonus"])
                  for mapping in contexts}
        expected = {(f"demo:target_{group}", f"demo:side_{group}", f"demo:bonus_{choice}")
                    for group in ("a", "b") for choice in ("a", "b")}
        self.assertEqual(actual, expected)
        self.assertEqual(len(contexts), 4)

        for kind in ("side", "bonus"):
            for suffix in ("a", "b"):
                pool_name = f"{kind}_{suffix}"
                rows[f"worldgen/template_pool/{pool_name}.json"] = pool(f"demo:{pool_name}_leaf")
                rows[f"structure/{pool_name}_leaf.nbt"] = template("minecraft:empty")
        release = self.jar("weighted-alias.jar", rows)
        report, files = structures.inspect(release, patterns=(root,))
        row, = report["sets"]
        self.assertNotIn("review", row)
        expected_templates = {"demo/structure/square.nbt", "demo/structure/leaf_a.nbt",
                              "demo/structure/leaf_b.nbt",
                              *(f"demo/structure/{kind}_{suffix}_leaf.nbt"
                                for kind in ("side", "bonus") for suffix in ("a", "b"))}
        self.assertEqual(set(row["templates"]), expected_templates)
        output = self.root / "weighted-alias.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertTrue({"data/" + name for name in expected_templates} <= set(archive.namelist()))
            self.assertEqual(json.loads(archive.read("data/demo/worldgen/structure/town.json")),
                             structure)

        # Same choice arities as the generated vanilla Trial Chambers binding
        # shape: one correlated three-way group, then independent 3- and 4-way
        # selections. No assertion about actual vanilla terrain or RNG order.
        shape = {"pool_aliases": [
            random_group_alias(*[([direct_alias("demo:ranged", f"demo:ranged_{i}"),
                                   direct_alias("demo:slow", f"demo:slow_{i}")], 1)
                                 for i in range(3)]),
            random_alias("demo:melee", *((f"demo:melee_{i}", 1) for i in range(3))),
            random_alias("demo:small", *((f"demo:small_{i}", 1) for i in range(4))),
        ]}
        contexts = [dict(mapping) for mapping in structures.pool_alias_contexts(shape)]
        self.assertEqual(len(contexts), 36)
        self.assertTrue(all(mapping["demo:ranged"][-1:] == mapping["demo:slow"][-1:]
                            for mapping in contexts))

    def test_weighted_alias_omitted_branch_and_selected_cycle_fail_closed(self):
        root = "demo/worldgen/structure_set/town.json"
        rows = direct_alias_data()
        structure = rows["worldgen/structure/town.json"]
        structure["pool_aliases"] = [
            direct_alias("demo:start_alias", "demo:square"),
            random_group_alias(([direct_alias("demo:connector", "demo:target_a")], 1), ([], 1)),
        ]
        release = self.jar("omitted-alias.jar", rows)
        report, files = structures.inspect(release, patterns=(root,))
        row, = report["sets"]
        self.assertEqual(row["review"]["demo/worldgen/template_pool/connector.json"],
                         "missing definition")
        self.assertIn("demo/structure/leaf_a.nbt", row["templates"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "omitted-alias.zip", release, report, files)

        structure["pool_aliases"][-1] = random_group_alias(
            ([direct_alias("demo:connector", "demo:target_a")], 1),
            ([direct_alias("demo:connector", "demo:connector")], 1))
        release = self.jar("possible-cycle.jar", rows)
        report, files = structures.inspect(release, patterns=(root,))
        row, = report["sets"]
        self.assertIn("cyclic selected pool alias", row["review"]["demo/worldgen/structure/town.json"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "possible-cycle.zip", release, report, files)

    def test_weighted_alias_requires_positive_signed_choices_and_bounded_expansion(self):
        maximum = structures.MAX_NATIVE_I32
        valid = {"pool_aliases": [random_alias("demo:a", ("demo:x", maximum))]}
        self.assertEqual(structures.pool_alias_contexts(valid), ((("demo:a", "demo:x"),),))
        for weight in (0, -1, True, 1.5, "1", maximum + 1):
            with self.subTest(weight=weight), self.assertRaisesRegex(ValueError, "invalid weighted pool alias weight"):
                structures.pool_alias_contexts(
                    {"pool_aliases": [random_alias("demo:a", ("demo:x", weight))]})
        invalid = [
            (random_alias("demo:a", ("demo:x", maximum), ("demo:y", 1)), "total exceeds"),
            (random_group_alias(([], maximum), ([], 1)), "total exceeds"),
            (dict(type="minecraft:random", alias="demo:a", targets=[dict(data="demo:x")]),
             "invalid weighted pool alias choice"),
            (dict(type="minecraft:random_group", groups=[dict(data="not a list", weight=1)]),
             "expected a list"),
        ]
        for binding, message in invalid:
            with self.subTest(binding=binding), self.assertRaisesRegex(ValueError, message):
                structures.pool_alias_contexts({"pool_aliases": [binding]})
        with self.assertRaisesRegex(ValueError, "duplicate selected pool alias"):
            structures.pool_alias_contexts({"pool_aliases": [
                direct_alias("demo:a", "demo:x"),
                random_group_alias(([direct_alias("demo:a", "demo:y")], 1), ([], 1)),
            ]})

        rows = data()
        rows["worldgen/structure/town.json"]["pool_aliases"] = [
            random_alias("demo:a", ("demo:x", 1), ("demo:y", 1)),
            random_alias("demo:b", ("demo:x", 1), ("demo:y", 1)),
        ]
        release = self.jar("weighted-context-limit.jar", rows)
        with patch.object(structures, "MAX_ALIAS_CONTEXTS", 2):
            report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("pool alias expansion exceeds context limit",
                      row["review"]["demo/worldgen/structure/town.json"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "weighted-context-limit.zip", release, report, files)
        with patch.object(structures, "MAX_ALIAS_EXPANSIONS", 1), self.assertRaisesRegex(ValueError, "work limit"):
            structures.pool_alias_contexts(valid)
        nested = {"pool_aliases": [random_group_alias(([direct_alias("demo:a", "demo:x")], 1))]}
        with patch.object(structures, "MAX_ALIAS_DEPTH", 1), self.assertRaisesRegex(ValueError, "depth limit"):
            structures.pool_alias_contexts(nested)

    def test_template_pool_fields_only_follow_real_jigsaw_palette_states(self):
        rows = data()
        rows["structures/square.nbt"] = template_pool_fields(
            [["demo:container", "minecraft:jigsaw"]],
            [(0, string("pool", "demo:not_a_connector")),
             (0, b"\x03" + name("pool") + struct.pack(">i", 7)),
             (1, string("pool", "demo:inn") + string("LootTable", "demo:chests/inn"))])
        release = self.jar("jigsaw-palette.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        meta = report["templates"]["demo/structure/square.nbt"]
        self.assertEqual(meta["pool"], ["demo:inn"])
        self.assertEqual(meta["loot"], ["demo:chests/inn"])
        self.assertEqual(set(meta["block"]), {"demo:container", "minecraft:jigsaw"})
        self.assertNotIn("demo/worldgen/template_pool/not_a_connector.json", row["resources"])
        self.assertIn("demo/structure/inn.nbt", row["templates"])
        structures.stage(self.root / "jigsaw-palette.zip", release, report, files)

    def test_template_jigsaw_refs_survive_palette_variants_and_reordered_nbt(self):
        rows = data()
        rows["structures/square.nbt"] = template_pool_fields(
            [["demo:container", "demo:other"], ["demo:container", "minecraft:jigsaw"]],
            [(0, b"\x03" + name("pool") + struct.pack(">i", 7)),
             (1, string("pool", "demo:inn")),
             (1, string("pool", ""))],
            palette_last=True, nbt_first=True)
        release = self.jar("late-palette.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertEqual(report["templates"]["demo/structure/square.nbt"]["pool"], ["demo:inn"])
        self.assertIn("demo/structure/inn.nbt", row["templates"])
        structures.stage(self.root / "late-palette.zip", release, report, files)

    def test_empty_jigsaw_pool_is_terminal_but_malformed_real_connector_is_review(self):
        rows = data()
        rows["structures/square.nbt"] = template_pool_fields(
            [["minecraft:jigsaw"]], [(0, string("pool", "")), (0, None)])
        release = self.jar("empty-jigsaw.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertEqual(report["templates"]["demo/structure/square.nbt"].get("pool", []), [])
        self.assertEqual(row["templates"], ["demo/structure/square.nbt"])
        structures.stage(self.root / "empty-jigsaw.zip", release, report, files)

        for field in (b"\x03" + name("pool") + struct.pack(">i", 7),
                      string("pool", "invalid id"),
                      string("pool", "demo:inn") + string("pool", "demo:inn")):
            with self.subTest(field=field):
                rows["structures/square.nbt"] = template_pool_fields(
                    [["minecraft:jigsaw"]], [(0, field)], palette_last=True, nbt_first=True)
                release = self.jar("bad-jigsaw.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("invalid or oversized structure NBT",
                              row["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-jigsaw.zip", release, report, files)

    def test_template_entity_vectors_accept_native_compact_coordinates_and_optional_nbt(self):
        for integer_type, integer_fmt, entity_type, entity_fmt in (
                (1, "b", 6, "d"), (2, "h", 5, "f"), (3, "i", 3, "i"), (4, "q", 4, "q")):
            with self.subTest(integer_type=integer_type, entity_type=entity_type):
                pos_values = (0.5, 1.25, 0.5) if entity_type in (5, 6) else (0, 1, 0)
                pos = coordinate_list("pos", entity_type, entity_fmt, pos_values)
                block = coordinate_list("blockPos", integer_type, integer_fmt, (0, 0, 0))
                rows = data()
                # The second entity intentionally omits its optional NBT.
                # Entity anchors are independent of the block bounding box.
                outside = coordinate_list("blockPos", integer_type, integer_fmt, (2, -1, 0))
                rows["structures/square.nbt"] = template_entity_vectors(
                    integer_type, integer_fmt, [block + pos + entity_nbt_fields(), pos + outside])
                release = self.jar(f"entity-vectors-{integer_type}.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                meta = report["templates"]["demo/structure/square.nbt"]
                self.assertEqual(meta["entity"], ["demo:entity"])
                self.assertEqual(meta["loot"], ["demo:chests/inn"])
                self.assertEqual(meta["size"], ["1 1 1"])
                self.assertIn("demo/structure/inn.nbt", row["templates"])
                structures.stage(self.root / f"entity-vectors-{integer_type}.zip", release, report, files)

    def test_template_entity_vectors_refuse_missing_wrong_types_nonfinite_and_overflow(self):
        pos = coordinate_list("pos", 6, "d", (0.5, 1.0, 0.5))
        block = coordinate_list("blockPos", 3, "i", (0, 0, 0))
        malformed = [
            block + entity_nbt_fields(),  # missing pos
            pos + entity_nbt_fields(),    # missing blockPos
            coordinate_list("pos", 6, "d", (0.5, 1.0)) + block,
            pos + coordinate_list("blockPos", 3, "i", (0, 0)),
            coordinate_list("pos", 1, "b", (0, 1, 0)) + block,
            pos + coordinate_list("blockPos", 5, "f", (0.0, 0.0, 0.0)),
            pos + coordinate_list("blockPos", 4, "q", (1 << 31, 0, 0)),
            pos + coordinate_list("blockPos", 4, "q", (-(1 << 31) - 1, 0, 0)),
            coordinate_list("pos", 6, "d", (float("nan"), 1.0, 0.5)) + block,
            coordinate_list("pos", 5, "f", (float("inf"), 1.0, 0.5)) + block,
            pos + pos + block,  # ambiguous duplicate coordinate
            pos + block + block,
        ]
        for entity in malformed:
            with self.subTest(entity=entity):
                rows = data()
                rows["structures/square.nbt"] = template_entity_vectors(3, "i", [entity])
                release = self.jar("bad-entity-vectors.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("invalid or oversized structure NBT",
                              row["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-entity-vectors.zip", release, report, files)

        for kwargs in (dict(size=(1 << 31, 1, 1)), dict(block_pos=(0, -(1 << 31) - 1, 0))):
            with self.subTest(kwargs=kwargs):
                rows = data()
                rows["structures/square.nbt"] = template_entity_vectors(4, "q", [pos + block], **kwargs)
                release = self.jar("overflow-template-vectors.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("invalid or oversized structure NBT",
                              row["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "overflow-template-vectors.zip", release, report, files)

    def test_raw_pool_processor_refs_distinguish_named_definitions_and_inline_shapes(self):
        path = "demo/worldgen/template_pool/square.json"
        rows = data()
        element = rows["worldgen/template_pool/square.json"]["elements"][0]["element"]
        element["processors"] = {"processors": []}
        rows["worldgen/processor_list/processors.json"] = [dict(processor_type="minecraft:nop")]
        release = self.jar("processor-shapes.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        output = self.root / "processor-shapes.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            staged = json.loads(archive.read("data/" + path))
            self.assertEqual(staged["elements"][0]["element"]["processors"], {"processors": []})
            self.assertEqual(json.loads(archive.read("data/demo/worldgen/processor_list/processors.json")),
                             [dict(processor_type="minecraft:nop")])

        for processors, message in [
                ({"processors": [dict(processor_type="minecraft:nop")]}, "nonempty inline pool processors"),
                ([], "invalid pool processor reference"),
                ({"processors": [], "extra": 1}, "invalid inline pool processor reference")]:
            with self.subTest(processors=processors):
                rows = data()
                rows["worldgen/template_pool/square.json"]["elements"][0]["element"]["processors"] = processors
                release = self.jar("bad-processor-ref.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-processor-ref.zip", release, report, files)

        rows = data()
        entry = rows["worldgen/template_pool/square.json"]["elements"][0]
        child = dict(entry["element"], processors={"processors": [dict(processor_type="minecraft:nop")]})
        entry["element"] = dict(element_type="minecraft:list_pool_element", projection="rigid", elements=[child])
        release = self.jar("nested-inline-processor.jar", rows)
        report, _ = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("nonempty inline pool processors", row["review"][path])

        rows = data()
        rows["worldgen/processor_list/processors.json"] = "demo:other"
        release = self.jar("processor-definition-alias.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("processor-list definition must be an object or array",
                      row["review"]["demo/worldgen/processor_list/processors.json"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "processor-definition-alias.zip", release, report, files)

    def test_raw_template_pool_weights_are_explicit_with_existing_jigsaw_range(self):
        path = "demo/worldgen/template_pool/square.json"
        for weight in (None, 0, True, 151):
            with self.subTest(weight=weight):
                rows = data()
                entry = rows["worldgen/template_pool/square.json"]["elements"][0]
                if weight is None:
                    del entry["weight"]
                else:
                    entry["weight"] = weight
                release = self.jar("bad-pool-weight.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("invalid weight", row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-pool-weight.zip", release, report, files)

        rows = data()
        rows["worldgen/template_pool/square.json"]["elements"][0]["weight"] = 150
        release = self.jar("valid-pool-weight.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        output = self.root / "valid-pool-weight.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(json.loads(archive.read("data/" + path))["elements"][0]["weight"], 150)

    def test_raw_template_pool_expanded_weight_has_bounded_admission(self):
        def fixture(pool_name, total):
            rows = data()
            # Both pools remain distinct, with a genuine named fallback.
            # The limit applies to each raw pool, not their combined weights.
            rows["worldgen/template_pool/square.json"]["fallback"] = "demo:inn"
            for name in ("square", "inn"):
                row = rows[f"worldgen/template_pool/{name}.json"]
                row["elements"][0]["weight"] = 150
            row = rows[f"worldgen/template_pool/{pool_name}.json"]
            element = row["elements"][0]["element"]
            full, tail = divmod(total, 150)
            row["elements"] = [dict(element=element, weight=150) for _ in range(full)]
            if tail:
                row["elements"].append(dict(element=element, weight=tail))
            return rows

        accepted = (("square", 150), ("square", 65535), ("square", 65536), ("inn", 65536))
        for index, (pool_name, total) in enumerate(accepted):
            with self.subTest(pool=pool_name, total=total):
                path = f"demo/worldgen/template_pool/{pool_name}.json"
                rows = fixture(pool_name, total)
                release = self.jar(f"bounded-pool-weight-{index}.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertIn("demo/worldgen/template_pool/square.json", row["resources"])
                self.assertIn("demo/worldgen/template_pool/inn.json", row["resources"])
                self.assertIn("demo/worldgen/processor_list/processors.json", row["resources"])
                output = self.root / f"bounded-pool-weight-{index}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    raw = archive.read("data/" + path)
                    self.assertEqual(raw, release.data[path][1])
                    self.assertEqual(sum(entry["weight"] for entry in json.loads(raw)["elements"]), total)
                    self.assertEqual(archive.read("data/demo/worldgen/template_pool/inn.json"),
                                     release.data["demo/worldgen/template_pool/inn.json"][1])
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"),
                                     rows["structures/square.nbt"])

        refused = (("square", 65537), ("inn", 65537), ("square", 131072))
        for index, (pool_name, total) in enumerate(refused):
            with self.subTest(pool=pool_name, total=total):
                path = f"demo/worldgen/template_pool/{pool_name}.json"
                release = self.jar(f"oversize-pool-weight-{index}.jar", fixture(pool_name, total))
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("review template-pool expanded weight above bounded admission", row["review"][path])
                output = self.root / f"blocked-pool-weight-{index}.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_empty_start_pool_is_review_but_shared_empty_fallback_is_allowed(self):
        rows = data()
        town = "demo/worldgen/structure_set/town.json"
        empty_root = "demo/worldgen/structure_set/empty_start.json"
        empty_pool = "demo/worldgen/template_pool/empty_local.json"
        empty_structure = "demo/worldgen/structure/empty_start.json"
        rows["worldgen/template_pool/empty_local.json"] = dict(fallback="minecraft:empty", elements=[])
        rows["worldgen/template_pool/square.json"]["fallback"] = "demo:empty_local"
        rows["worldgen/structure/empty_start.json"] = dict(
            rows["worldgen/structure/town.json"], start_pool="demo:empty_local")
        rows["worldgen/structure_set/empty_start.json"] = dict(
            rows["worldgen/structure_set/town.json"],
            structures=[dict(structure="demo:empty_start", weight=1)])
        release = self.jar("empty-start.jar", rows)
        report, files = structures.inspect(release)
        by_root = {row["root"]: row for row in report["sets"]}
        self.assertNotIn("review", by_root[town])
        self.assertIn(empty_pool, by_root[town]["resources"])
        self.assertIn("empty start pool", by_root[empty_root]["review"][empty_structure])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "empty-start.zip", release, report, files)

        report, files = structures.inspect(release, patterns=(town,))
        output = self.root / "empty-fallback.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(json.loads(archive.read("data/" + empty_pool))["elements"], [])

    def test_resolved_empty_engine_start_branch_is_review(self):
        rows = data()
        structure = rows["worldgen/structure/town.json"]
        structure["start_pool"] = "demo:start"
        structure["pool_aliases"] = [
            random_alias("demo:start", ("minecraft:empty", 1), ("demo:square", 1)),
        ]
        release = self.jar("empty-alias-start.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("empty start pool minecraft:empty", row["review"]["demo/worldgen/structure/town.json"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "empty-alias-start.zip", release, report, files)

    def test_named_processor_rules_preserve_supported_raw_state_and_predicate_shapes(self):
        rows = data()
        path = "demo/worldgen/processor_list/processors.json"
        rules = [
            dict(input_predicate=dict(predicate_type="always_true"), output_state="minecraft:air",
                 position_predicate=dict(predicate_type="minecraft:always_true")),
            dict(input_predicate=dict(predicate_type="always_true"), output_state="minecraft:air",
                 position_predicate=dict(predicate_type="linear_pos")),
            dict(input_predicate=dict(predicate_type="minecraft:block_match", block="stone"),
                 output_state=dict(Name="minecraft:chest", Properties=dict(facing="north")),
                 location_predicate=dict(predicate_type="minecraft:tag_match", tag="#minecraft:logs"),
                 block_entity_modifier=dict(type="minecraft:append_loot", loot_table="demo:processor_only")),
            dict(input_predicate=dict(predicate_type="minecraft:blockstate_match",
                                      block_state=dict(id="minecraft:oak_log", properties=dict(axis="y"))),
                 output_state=dict(id="minecraft:stone"), position_predicate=None,
                 location_predicate=None, block_entity_modifier=None),
            dict(input_predicate=dict(predicate_type="random_block_match", block="minecraft:stone",
                                      probability=0.25), output_state="stone",
                 position_predicate=dict(predicate_type="linear_pos", min_dist=2, max_dist=12,
                                         min_chance=0, max_chance=1)),
            dict(input_predicate=dict(predicate_type="random_blockstate_match", block="stone", probability=1),
                 output_state="minecraft:stone", position_predicate=dict(
                     predicate_type="axis_aligned_linear_pos", axis="X", max_dist=7, max_chance=0.8),
                 block_entity_modifier=dict(type="clear")),
            dict(input_predicate=dict(predicate_type="minecraft:random_blockstate_match",
                                      block_state="minecraft:stone", probability=0),
                 output_state=dict(Name="minecraft:stone"),
                 position_predicate=dict(predicate_type="axis_aligned_linear_pos"),
                 block_entity_modifier=dict(type="passthrough")),
        ]
        rows["loot_table/processor_only.json"] = dict(type="minecraft:chest", pools=[])
        rows["worldgen/processor_list/processors.json"] = dict(
            processors=[dict(processor_type="minecraft:rule", rules=rules)])
        release = self.jar("valid-rules.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertIn("demo/loot_table/processor_only.json", row["resources"])
        output = self.root / "valid-rules.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path),
                             json.dumps(rows["worldgen/processor_list/processors.json"]).encode())
            self.assertIn("data/demo/loot_table/processor_only.json", archive.namelist())

    def test_invalid_raw_processor_rule_fields_require_review_before_staging(self):
        path = "demo/worldgen/processor_list/processors.json"
        good = dict(input_predicate=dict(predicate_type="always_true"), output_state="minecraft:stone")
        invalid = [
            ({}, "rule requires"),
            (dict(input_predicate=good["input_predicate"]), "rule requires"),
            (dict(output_state=good["output_state"]), "rule requires"),
            (dict(good, input_predicate=dict(predicate_type="demo:custom")), "unsupported rule predicate"),
            (dict(good, input_predicate=dict(predicate_type="blockstate_match")), "exactly one"),
            (dict(good, input_predicate=dict(predicate_type="blockstate_match", block="stone",
                                              block_state="air")), "exactly one"),
            (dict(good, input_predicate=dict(predicate_type="random_block_match", block="stone")),
             "invalid rule probability"),
            (dict(good, input_predicate=dict(predicate_type="random_block_match", block="stone", probability=True)),
             "invalid rule probability"),
            (dict(good, input_predicate=dict(predicate_type="random_blockstate_match", block_state="stone",
                                              probability=1.1)), "invalid rule probability"),
            (dict(good, output_state=dict(id="stone", Name="stone")), "ambiguous or missing rule state"),
            (dict(good, output_state=dict(properties={})), "ambiguous or missing rule state"),
            (dict(good, output_state=dict(id="stone", properties={}, Properties={})),
             "ambiguous or missing rule state"),
            (dict(good, output_state=dict(id="stone", properties=dict(axis=1))), "invalid rule state properties"),
            (dict(good, output_state=dict(id="stone", properties=None)), "expected an object"),
            (dict(good, location_predicate=dict(predicate_type="blockstate_match")), "exactly one"),
            (dict(good, position_predicate=dict(predicate_type="demo:custom")), "unsupported position rule"),
            (dict(good, position_predicate=dict(predicate_type="always_true", min_chance=0.5)),
             "unsupported position rule fields"),
            (dict(good, position_predicate=dict(predicate_type="minecraft:linear_pos",
                                                min_distance=20, max_dist=40)),
             "unsupported position rule fields"),
            (dict(good, position_predicate=dict(predicate_type="linear_pos", axis="x")),
             "unsupported position rule fields"),
            (dict(good, position_predicate=dict(predicate_type="axis_aligned_linear_pos",
                                                axis="z", max_probability=0.5)),
             "unsupported position rule fields"),
            (dict(good, position_predicate=dict(predicate_type="minecraft:axis_aligned_linear_pos",
                                                min_dist=2, max_dist=8, extra=None)),
             "unsupported position rule fields"),
            (dict(good, position_predicate=[]), "expected an object"),
            (dict(good, position_predicate=dict(predicate_type="axis_aligned_linear_pos", axis="bad")),
             "invalid position rule axis"),
            (dict(good, position_predicate=dict(predicate_type="linear_pos", min_dist=True)),
             "invalid position rule distance"),
            (dict(good, position_predicate=dict(predicate_type="linear_pos", max_dist=1 << 31)),
             "invalid position rule distance"),
            (dict(good, position_predicate=dict(predicate_type="linear_pos", min_dist=-(1 << 31), max_dist=7)),
             "invalid position rule distance"),
            (dict(good, position_predicate=dict(predicate_type="linear_pos", min_chance=-0.01)),
             "invalid rule probability"),
            (dict(good, block_entity_modifier={}), "invalid structure reference"),
            (dict(good, block_entity_modifier=False), "expected an object"),
            (dict(good, block_entity_modifier=dict(type="append_static", data={})), "review block entity modifier"),
        ]
        for rule, message in invalid:
            with self.subTest(rule=rule):
                rows = data()
                rows["worldgen/processor_list/processors.json"] = dict(
                    processors=[dict(processor_type="minecraft:rule", rules=[rule])])
                release = self.jar("invalid-rule.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "invalid-rule.zip", release, report, files)

    def test_raw_processor_scalar_fields_and_integer_providers_preserve_native_formats(self):
        rows = data()
        path = "demo/worldgen/processor_list/processors.json"
        nop = dict(processor_type="minecraft:nop")
        processors = [
            dict(processor_type="minecraft:block_rot", integrity=0.5, rottable_blocks="#minecraft:logs"),
            dict(processor_type="minecraft:block_rot", integrity=1, rottable_blocks=["stone", "minecraft:dirt"]),
            dict(processor_type="minecraft:block_rot", integrity=1, rottable_blocks=None),
            dict(processor_type="minecraft:block_age", mossiness=0),
            dict(processor_type="minecraft:block_ignore", blocks=[
                "minecraft:air", dict(Name="minecraft:oak_log", Properties=dict(axis="x"))]),
            dict(processor_type="minecraft:gravity"),
            dict(processor_type="minecraft:gravity", heightmap="OCEAN_FLOOR_WG", offset=-2),
            dict(processor_type="minecraft:protected_blocks", value="#minecraft:logs"),
            dict(processor_type="moddedmc:position_loot_seed", block="minecraft:chest"),
            dict(processor_type="minecraft:capped", limit=0, delegate=nop),
            dict(processor_type="minecraft:capped", limit=dict(type="minecraft:uniform",
                 min_inclusive=1, max_inclusive=(1 << 31) - 1), delegate=nop),
            dict(processor_type="minecraft:capped", limit=dict(type="minecraft:weighted_list", distribution=[
                 dict(weight=(1 << 31) - 2, data=1), dict(weight=1, data=2)]), delegate=nop),
            dict(processor_type="minecraft:capped", value=dict(type="minecraft:constant", value=2), delegate=nop),
            dict(processor_type="minecraft:capped", limit=dict(type="minecraft:weighted_list", distribution=[
                dict(weight=1, data=dict(type="minecraft:uniform", min_inclusive=1, max_inclusive=3)),
                dict(weight=2, data=dict(type="minecraft:biased_to_bottom", min_inclusive=2, max_inclusive=6)),
                dict(weight=3, data=dict(type="minecraft:very_biased_to_bottom", min_inclusive=2, max_inclusive=6)),
                dict(weight=4, data=dict(type="minecraft:clamped", source=7, min_inclusive=1, max_inclusive=6)),
                dict(weight=5, data=dict(type="minecraft:trapezoid", min=1, max=5, plateau=2)),
                dict(weight=6, data=dict(type="minecraft:clamped_normal", mean=2.5, deviation=1.5,
                                         min_inclusive=1, max_inclusive=7)),
            ]), delegate=dict(processor_type="minecraft:block_age", mossiness=0.5)),
        ]
        rows["worldgen/processor_list/processors.json"] = dict(processors=processors)
        release = self.jar("scalar-processors.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        output = self.root / "scalar-processors.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path),
                             json.dumps(rows["worldgen/processor_list/processors.json"]).encode())

    def test_raw_gravity_offset_keeps_bounded_authored_vertical_reach(self):
        path = "demo/worldgen/processor_list/processors.json"
        for index, fields in enumerate(({}, {"offset": 0}, {"offset": -2},
                                        {"offset": -4064}, {"offset": 4064})):
            with self.subTest(fields=fields):
                rows = data()
                processor = dict(processor_type="minecraft:gravity", **fields)
                rows["worldgen/processor_list/processors.json"] = dict(processors=[processor])
                release = self.jar(f"bounded-gravity-{index}.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                output = self.root / f"bounded-gravity-{index}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    raw = archive.read("data/" + path)
                    self.assertEqual(raw, release.data[path][1])
                    self.assertEqual(json.loads(raw)["processors"], [processor])

        invalid = [
            *[(value, "invalid processor gravity offset")
              for value in (None, True, False, 1.5, "2", -(1 << 31) - 1, 1 << 31)],
            *[(value, "review processor gravity offset outside bounded vertical reach")
              for value in (-4065, 4065, -(1 << 31), (1 << 31) - 1)],
        ]
        for index, (offset, diagnostic) in enumerate(invalid):
            with self.subTest(offset=offset):
                rows = data()
                rows["worldgen/processor_list/processors.json"] = dict(processors=[
                    dict(processor_type="minecraft:gravity", offset=offset)])
                release = self.jar(f"invalid-gravity-{index}.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(diagnostic, row["review"][path])
                output = self.root / f"blocked-gravity-{index}.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_adopted_nested_caps_preserve_raw_definitions_and_loot_closure(self):
        rows = data()
        processor_path = "worldgen/processor_list/processors.json"

        def capped(limit, delegate):
            return dict(processor_type="minecraft:capped", limit=limit, delegate=delegate)

        def loot_rule(name):
            return dict(processor_type="minecraft:rule", rules=[
                dict(input_predicate=dict(predicate_type="minecraft:always_true"),
                     output_state="minecraft:chest",
                     block_entity_modifier=dict(type="minecraft:append_loot", loot_table=name))])

        deep = loot_rule("demo:deep_cap")
        for _ in range(structures.MAX_CAPPED_CHAIN):
            deep = capped(1, deep)
        rows[processor_path] = dict(processors=[
            capped(0, capped(dict(type="minecraft:constant", value=1), loot_rule("demo:nested_cap"))),
            capped(1, loot_rule("demo:sibling_cap")),
            deep,
        ])
        loot_paths = [f"loot_table/{name}.json" for name in ("nested_cap", "sibling_cap", "deep_cap")]
        for path in loot_paths:
            rows[path] = dict(type="minecraft:chest", pools=[])
        release = self.jar("nested-caps.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        for path in [processor_path, *loot_paths]:
            self.assertIn("demo/" + path, row["resources"])
        output = self.root / "nested-caps.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            for path in [processor_path, *loot_paths]:
                self.assertEqual(archive.read("data/demo/" + path), json.dumps(rows[path]).encode())

        # Even a terminal under a zero limit must have its named definition.
        del rows[loot_paths[0]]
        release = self.jar("nested-caps-missing.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertEqual(row["review"]["demo/" + loot_paths[0]], "missing definition")
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "nested-caps-missing.zip", release, report, files)

    def test_invalid_raw_processor_scalar_fields_and_providers_require_review(self):
        path = "demo/worldgen/processor_list/processors.json"
        nop = dict(processor_type="minecraft:nop")
        def capped(limit):
            return dict(processor_type="minecraft:capped", limit=limit, delegate=nop)

        too_deep = nop
        for _ in range(structures.MAX_CAPPED_CHAIN + 1):
            too_deep = dict(processor_type="minecraft:capped", limit=1, delegate=too_deep)
        invalid = [
            (dict(processor_type="minecraft:block_rot"), "invalid processor integrity probability"),
            (dict(processor_type="minecraft:block_rot", integrity=False), "invalid processor integrity probability"),
            (dict(processor_type="minecraft:block_rot", integrity=1, rottable_blocks=[1]), "invalid structure reference"),
            (dict(processor_type="minecraft:block_age", mossiness=1.01), "invalid processor mossiness probability"),
            (dict(processor_type="minecraft:block_ignore", blocks=[dict(id="air", properties=1)]), "expected an object"),
            (dict(processor_type="minecraft:gravity", heightmap="UNKNOWN"), "unsupported processor heightmap"),
            (dict(processor_type="minecraft:gravity", offset=1 << 31), "invalid processor gravity offset"),
            (dict(processor_type="minecraft:protected_blocks"), "invalid structure reference"),
            (dict(processor_type="moddedmc:position_loot_seed"), "invalid structure reference"),
            (dict(processor_type="minecraft:capped", delegate=nop), "exactly one limit/value"),
            (dict(processor_type="minecraft:capped", limit=1, value=1, delegate=nop), "exactly one limit/value"),
            (capped(1 << 31), "invalid processor integer provider"),
            (capped(True), "expected an object"),
            (capped(dict(type="constant", value=1)), "unsupported processor integer provider"),
            (capped(dict(type="minecraft:constant", value=1.0)), "invalid processor integer constant"),
            (capped(dict(type="minecraft:uniform", min_inclusive=8, max_inclusive=7)), "inverted processor provider range"),
            (capped(dict(type="minecraft:uniform", min_inclusive=0, max_inclusive=(1 << 31) - 1)),
             "inclusive draw exceeds signed 32-bit range"),
            (capped(dict(type="minecraft:clamped", source=2, min_inclusive=5, max_inclusive=4)),
             "inverted processor provider range"),
            (capped(dict(type="minecraft:trapezoid", min=0, min_inclusive=0, max=7, plateau=1)),
             "exactly one min_inclusive/min"),
            (capped(dict(type="minecraft:trapezoid", min=-(1 << 31), max=-(1 << 31) + 1, plateau=0)),
             "invalid processor provider plateau"),
            (capped(dict(type="minecraft:very_biased_to_bottom", min_inclusive=0, max_inclusive=2, inner=True)),
             "invalid processor provider inner"),
            (capped(dict(type="minecraft:very_biased_to_bottom", min_inclusive=0, max_inclusive=2, inner=2)),
             "unsupported processor provider inner"),
            (capped(dict(type="minecraft:clamped_normal", mean=0, deviation=-1, min_inclusive=0, max_inclusive=3)),
             "invalid clamped normal"),
            (capped(dict(type="minecraft:weighted_list", distribution=[])), "empty processor weighted distribution"),
            (capped(dict(type="minecraft:weighted_list", distribution=[dict(data=1, weight=-1)])), "invalid weight"),
            (capped(dict(type="minecraft:weighted_list", distribution=[
                dict(data=1, weight=(1 << 31) - 1), dict(data=2, weight=1)])), "total weight exceeds"),
            (capped(dict(type="minecraft:clamped", min_inclusive=1, max_inclusive=2)), "expected an object"),
            (too_deep, "capped processor delegate nesting limit"),
            (dict(processor_type="minecraft:capped", limit=1, delegate=capped(True)),
             "expected an object"),
            (dict(processor_type="minecraft:capped", limit=1,
                  delegate=dict(processor_type="minecraft:capped", delegate=nop)),
             "exactly one limit/value"),
            (dict(processor_type="minecraft:capped", limit=1,
                  delegate=dict(processor_type="minecraft:capped", limit=2,
                                delegate=dict(processor_type="demo:unknown"))),
             "custom processor demo:unknown"),
            (dict(processor_type="minecraft:capped", limit=1,
                  delegate=dict(processor_type="minecraft:capped", limit=2,
                                delegate=dict(processor_type="minecraft:gravity", offset=2))),
             "unsupported capped delegate minecraft:gravity"),
            (dict(processor_type="minecraft:capped", limit=1,
                  delegate=dict(processor_type="minecraft:gravity", offset=2)),
             "unsupported capped delegate minecraft:gravity"),
            (dict(processor_type="minecraft:capped", limit=1), "expected an object"),
        ]
        for processor, message in invalid:
            with self.subTest(processor=processor):
                rows = data()
                rows["worldgen/processor_list/processors.json"] = dict(processors=[processor])
                release = self.jar("invalid-scalar-processor.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "invalid-scalar-processor.zip", release, report, files)

    def test_raw_jigsaw_and_placement_metadata_keep_native_defaults_and_large_salt(self):
        rows = data()
        root = "demo/worldgen/structure_set/town.json"
        structure_path = "demo/worldgen/structure/town.json"
        rows["worldgen/structure/town.json"].update(
            step="underground_structures", size=20, terrain_adaptation="beard_box",
            start_jigsaw_name="demo:entrance", max_distance_from_center=dict(horizontal=128),
            project_start_to_heightmap="WORLD_SURFACE_WG", liquid_settings="ignore_waterlogging",
            start_height=dict(type="minecraft:uniform", min_inclusive=dict(absolute=60),
                              max_inclusive=dict(absolute=60)),
            dimension_padding=0, use_expansion_hack=False)
        rows["worldgen/structure_set/town.json"]["placement"].update(
            locate_offset=[-16, 0, 16], salt=(1 << 32) + 23, frequency=0.125,
            frequency_reduction_method="legacy_type_3", spread_type="triangular", exclusion_zone=None)
        release = self.jar("valid-placement-meta.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        output = self.root / "valid-placement-meta.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            for path in (root, structure_path):
                self.assertEqual(archive.read("data/" + path),
                                 json.dumps(rows[path.removeprefix("demo/")]).encode())

        # Optional nulls and low-32-bit signed Java salt handling remain valid.
        rows = data()
        rows["worldgen/structure/town.json"].update(
            size=0, terrain_adaptation=None, start_jigsaw_name=None,
            max_distance_from_center=128, use_expansion_hack=None, dimension_padding=None,
            height=dict(type="constant", value=dict(absolute=0)))
        rows["worldgen/structure_set/town.json"]["placement"].update(
            salt=-(1 << 32), frequency=None, frequency_reduction_method=None,
            spread_type=None, exclusion_zone=None)
        report, _ = structures.inspect(self.jar("wrapped-salt.jar", rows))
        row, = report["sets"]
        self.assertNotIn("review", row)

    def test_native_structure_json_size_boundary_and_stage_receipts(self):
        limit = structures.MAX_NATIVE_STRUCTURE_JSON
        for kind in (structures.SET, structures.STRUCTURE):
            name = kind + "/town.json"
            path = "demo/" + name
            with self.subTest(kind=kind):
                rows = data()
                raw = json.dumps(rows[name]).encode()
                self.assertLess(len(raw), limit)
                raw += b" " * (limit - len(raw))
                rows[name] = raw
                accepted = self.jar("size-boundary.jar", rows)
                report, files = structures.inspect(accepted)
                self.assertNotIn("review", report["sets"][0])
                output = self.root / (kind.split("/")[-1] + "-size-boundary.zip")
                structures.stage(output, accepted, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/" + path), raw)

                # The local port inspection sees the same runtime byte limit.
                port = self.root / ("port-" + kind.split("/")[-1])
                for member, (_, value) in accepted.data.items():
                    dest = port / "resources/data" / member
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    dest.write_bytes(value)
                local, local_files = structures.inspect(accepted, port=port)
                self.assertNotIn("review", local["sets"][0])
                self.assertEqual(local_files[path], raw)

                too_large = raw + b" "
                self.assertEqual(len(too_large), limit + 1)
                rows[name] = too_large
                rejected = self.jar("size-overflow.jar", rows)
                diagnostic = "structure JSON exceeds native 8 MiB size limit"
                unresolved, rejected_files = structures.inspect(rejected)
                self.assertIn(diagnostic, unresolved["sets"][0]["review"][path])
                refused_output = self.root / "oversized-structure.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(refused_output, rejected, unresolved, rejected_files)
                self.assertFalse(refused_output.exists())

                (port / "resources/data" / path).write_bytes(too_large)
                local, _ = structures.inspect(accepted, port=port)
                self.assertIn(diagnostic, local["sets"][0]["review"][path])

                # The semantic hash is unchanged by whitespace, so an
                # otherwise coherent forged/old report must still refuse raw
                # publication even when its exact bytes match the new release.
                self.assertEqual(accepted.hashes["data", path], rejected.hashes["data", path])
                report["sha256"] = rejected.sha256
                report["json_raw_hashes"][path] = hashlib.sha256(too_large).hexdigest()
                files[path] = too_large
                with self.assertRaisesRegex(ValueError, diagnostic):
                    structures.stage(refused_output, rejected, report, files)
                self.assertFalse(refused_output.exists())

    def test_jigsaw_shared_optional_types_keep_exact_raw_absent_null_and_values(self):
        path = "demo/worldgen/structure/town.json"
        for i, values in enumerate((
                {},
                dict(is_beached=None, mineshaft_type=None, biome_temp=None,
                     cluster_probability=None, large_probability=None, setups=[]),
                dict(is_beached=True, mineshaft_type="normal", biome_temp="warm",
                     cluster_probability=0, large_probability=0.25, setups=[]))):
            with self.subTest(values=values):
                rows = data()
                rows["worldgen/structure/town.json"].update(values)
                release = self.jar("jigsaw-shared-types.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                output = self.root / f"jigsaw-shared-types-{i}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/" + path),
                                     json.dumps(rows["worldgen/structure/town.json"]).encode())

    def test_jigsaw_malformed_shared_fields_require_review_before_staging(self):
        path = "demo/worldgen/structure/town.json"
        invalid = [
            ("is_beached", "false"), ("is_beached", 0),
            ("mineshaft_type", 1), ("mineshaft_type", []),
            ("biome_temp", True), ("biome_temp", {}),
            ("cluster_probability", "0.1"), ("cluster_probability", False),
            ("large_probability", []), ("large_probability", "1"),
            ("setups", None), ("setups", {}), ("setups", [{}]),
            ("setups", [dict(placement="on_land_surface", air_pocket_probability=0.0,
                             mossiness=0.0, overgrown=False, vines=False,
                             can_be_cold=False, replace_with_blackstone=False, weight=1.0)]),
        ]
        output = self.root / "bad-jigsaw-shared-types.zip"
        for field, value in invalid:
            with self.subTest(field=field, value=value):
                rows = data()
                rows["worldgen/structure/town.json"][field] = value
                release = self.jar("bad-jigsaw-shared-types.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                message = ("unsupported Jigsaw setups" if field == "setups"
                           else f"invalid shared structure field {field}")
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_jigsaw_shared_float_fields_admit_finite_boundary_and_refuse_overflow(self):
        path = "demo/worldgen/structure/town.json"
        source = "worldgen/structure/town.json"
        boundary = float.fromhex("0x1.fffffep+127")  # exact maximum finite binary32
        for i, pair in enumerate(((boundary, -boundary), (-boundary, boundary))):
            with self.subTest(pair=pair):
                rows = data()
                rows[source].update(cluster_probability=pair[0], large_probability=pair[1])
                release = self.jar("jigsaw-f32-boundary.jar", rows)
                report, files = structures.inspect(release)
                self.assertNotIn("review", report["sets"][0])
                output = self.root / f"jigsaw-f32-boundary-{i}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/" + path),
                                     json.dumps(rows[source]).encode())

        output = self.root / "jigsaw-f32-overflow.zip"
        for field in ("cluster_probability", "large_probability"):
            for value in (1e39, -1e39, 10 ** 309, -(10 ** 309)):
                with self.subTest(field=field, value=value):
                    rows = data()
                    rows[source][field] = value
                    release = self.jar("jigsaw-f32-overflow.jar", rows)
                    report, files = structures.inspect(release)
                    diagnostic = f"shared structure field {field} outside finite f32 admission"
                    self.assertIn(diagnostic, report["sets"][0]["review"][path])
                    with self.assertRaisesRegex(ValueError, "unresolved"):
                        structures.stage(output, release, report, files)
                    self.assertFalse(output.exists())

    def test_native_height_provider_shapes_and_optional_defaults(self):
        for provider in (
                -80, -(1 << 15), (1 << 15) - 1,
                dict(above_bottom=0), dict(below_top=0), dict(relative_to_sea_level=1),
                dict(type="minecraft:constant", value=dict(absolute=0)),
                dict(type="minecraft:trapezoid", min_inclusive=dict(absolute=-64), max_inclusive=32),
                dict(type="minecraft:trapezoid", min_inclusive=0, max_inclusive=32, plateau=2),
                dict(type="minecraft:very_biased_to_bottom", min_inclusive=0, max_inclusive=32),
                dict(type="very_biased_to_bottom", min_inclusive=dict(above_bottom=0),
                     max_inclusive=dict(below_top=0), inner=2),
                dict(type="minecraft:very_biased_to_bottom", min_inclusive=1, max_inclusive=2,
                     inner=(1 << 31) - 1 - (1 << 18))):
            with self.subTest(provider=provider):
                rows = data()
                rows["worldgen/structure/town.json"]["start_height"] = provider
                release = self.jar("height-provider.jar", rows)
                report, _ = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)

        rows = data()
        rows["worldgen/structure/town.json"].update(start_height=1, height=2)
        release = self.jar("two-heights.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("ambiguous structure start_height and height",
                      row["review"]["demo/worldgen/structure/town.json"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "two-heights.zip", release, report, files)

    def test_same_kind_height_order_before_staging(self):
        path = "demo/worldgen/structure/town.json"
        # Dimension-independent order. Below-top offsets run in the opposite
        # direction from absolute, above-bottom and relative-to-sea-level.
        valid = [
            ("uniform", -10, dict(absolute=0)),
            ("trapezoid", dict(below_top=5), dict(below_top=2)),
            ("very_biased_to_bottom", dict(above_bottom=10), dict(above_bottom=20)),
            ("uniform", dict(relative_to_sea_level=-2), dict(relative_to_sea_level=1)),
            ("trapezoid", dict(below_top=2), dict(below_top=2)),
            ("uniform", 4, dict(absolute=4)),
            # Mixed anchors cannot be ordered without the dimension.
            ("very_biased_to_bottom", dict(above_bottom=20), dict(below_top=40)),
        ]
        invalid = [
            ("uniform", 12, 11),
            ("trapezoid", dict(absolute=12), 11),
            ("uniform", 12, dict(absolute=11)),
            ("very_biased_to_bottom", dict(above_bottom=3), dict(above_bottom=2)),
            ("uniform", dict(below_top=2), dict(below_top=3)),
            ("trapezoid", dict(below_top=2), dict(below_top=3)),
            ("very_biased_to_bottom", dict(relative_to_sea_level=3), dict(relative_to_sea_level=2)),
        ]
        for i, (kind, low, high) in enumerate(valid + invalid):
            allowed = i < len(valid)
            with self.subTest(kind=kind, low=low, high=high, allowed=allowed):
                rows = data()
                rows["worldgen/structure/town.json"]["start_height"] = dict(
                    type="minecraft:" + kind, min_inclusive=low, max_inclusive=high)
                release = self.jar("height-order.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                output = self.root / f"height-order-{i}.zip"
                if allowed:
                    self.assertNotIn("review", row)
                    structures.stage(output, release, report, files)
                    with zipfile.ZipFile(output) as archive:
                        self.assertEqual(archive.read("data/" + path),
                                         json.dumps(rows[path.removeprefix("demo/")]).encode())
                else:
                    self.assertIn("inverted structure height range", row["review"][path])
                    with self.assertRaisesRegex(ValueError, "unresolved"):
                        structures.stage(output, release, report, files)
                    self.assertFalse(output.exists())

    def test_raw_placement_metadata_requires_native_field_types_before_staging(self):
        path = "demo/worldgen/structure_set/town.json"
        invalid = [
            ("type", "random_spread", "unsupported raw type"),
            ("salt", None, "invalid raw structure placement salt"),
            ("salt", True, "invalid raw structure placement salt"),
            ("salt", 1 << 63, "invalid raw structure placement salt"),
            ("salt", 1 << 31, "invalid raw structure placement salt"),
            ("salt", -1, "invalid raw structure placement salt"),
            ("locate_offset", None, "expected a list"),
            ("locate_offset", [0, 0], "invalid structure locate_offset"),
            ("locate_offset", [0, 17, 0], "invalid structure locate_offset"),
            ("locate_offset", [False, 0, 0], "invalid structure locate_offset"),
            ("frequency", 2, "invalid structure placement frequency"),
            ("frequency", True, "invalid structure placement frequency"),
            ("frequency", "0.5", "invalid structure placement frequency"),
            ("frequency_reduction_method", "unknown", "unsupported structure frequency"),
            ("spread_type", "unknown", "unsupported random-spread distribution"),
            ("exclusion_zone", dict(other_set="demo:town"), "invalid structure exclusion radius"),
            ("exclusion_zone", dict(other_set="demo:town", chunk_count=-1), "negative structure exclusion radius"),
            ("exclusion_zone", dict(other_set="demo:town", chunk_count=1 << 31), "invalid structure exclusion radius"),
        ]
        for field, value, message in invalid:
            with self.subTest(field=field, value=value):
                rows = data()
                placement = rows["worldgen/structure_set/town.json"]["placement"]
                if field == "salt" and value is None:
                    del placement[field]
                else:
                    placement[field] = value
                release = self.jar("bad-placement-meta.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-placement-meta.zip", release, report, files)

    def test_raw_jigsaw_requires_step_depth_and_literal_biome_holders(self):
        path = "demo/worldgen/structure/town.json"
        invalid = [
            ("step", None, "structure generation step"),
            ("step", "minecraft:surface_structures", "structure generation step"),
            ("size", None, "Jigsaw depth"),
            ("size", True, "Jigsaw depth"),
            ("size", -1, "Jigsaw depth"),
            ("size", 21, "Jigsaw depth"),
            ("terrain_adaptation", "unknown", "structure terrain adaptation"),
            ("start_height", True, "expected an object"),
            ("start_height", dict(absolute=32768), "invalid native i16 vertical anchor"),
            ("start_height", dict(absolute=1, above_bottom=2), "ambiguous or missing vertical anchor"),
            ("start_height", dict(type="demo:custom"), "unsupported structure height provider"),
            ("start_height", dict(type="minecraft:uniform", min_inclusive=1), "expected an object"),
            ("start_height", dict(type="minecraft:trapezoid", min_inclusive=0, max_inclusive=32, plateau=-1),
             "negative structure height plateau"),
            ("start_height", dict(type="minecraft:very_biased_to_bottom", min_inclusive=1,
                                  max_inclusive=32, inner=0), "unsupported structure height inner"),
            ("start_height", dict(type="minecraft:very_biased_to_bottom", min_inclusive=1,
                                  max_inclusive=32, inner=(1 << 31) - (1 << 18)),
             "unsupported structure height inner"),
            ("start_height", dict(type="minecraft:very_biased_to_bottom", min_inclusive=1,
                                  max_inclusive=32, inner=1 << 31), "unsupported structure height inner"),
            ("project_start_to_heightmap", "OCEAN_FLOOR_WG", "unsupported Jigsaw start projection"),
            ("liquid_settings", "unknown", "unsupported Jigsaw liquid setting"),
            ("start_jigsaw_name", True, "invalid structure reference"),
            ("use_expansion_hack", 1, "invalid Jigsaw expansion flag"),
            ("max_distance_from_center", 129, "horizontal Jigsaw range"),
            ("max_distance_from_center", dict(vertical=16), "horizontal Jigsaw range"),
            ("max_distance_from_center", dict(horizontal=32, vertical=1 << 31), "vertical Jigsaw range"),
            ("dimension_padding", -1, "Jigsaw dimension padding"),
            ("biomes", dict(id="#demo:temperate", required=False), "invalid structure biome holder"),
        ]
        for field, value, message in invalid:
            with self.subTest(field=field, value=value):
                rows = data()
                structure = rows["worldgen/structure/town.json"]
                if value is None:
                    del structure[field]
                else:
                    structure[field] = value
                release = self.jar("bad-jigsaw-meta.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-jigsaw-meta.zip", release, report, files)

    def test_explicit_jigsaw_placement_predicates_need_review(self):
        path = "demo/worldgen/structure/town.json"
        # Native Jigsaw has no consumer for these top-level fields. A source
        # condition cannot be treated as honored just because its JSON parses.
        for field, value in [
            ("predicate", {"type": "demo:substrate", "block": "minecraft:stone"}),
            ("predicates", [{"condition": "demo:block", "inverse": True}]),
            ("predicate", {}),
            ("predicates", []),
        ]:
            with self.subTest(field=field, value=value):
                rows = data()
                rows["worldgen/structure/town.json"][field] = value
                release = self.jar("unhandled-jigsaw-predicate.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("unsupported Jigsaw placement predicates", row["review"][path])
                output = self.root / "unhandled-jigsaw-predicate.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

        # No predicate and explicit nulls remain as before; do not impose
        # a new generic unknown-field policy or normalize the staged bytes.
        rows = data()
        rows["worldgen/structure/town.json"].update(
            predicate=None, predicates=None, tags="demo:descriptive_tag")
        release = self.jar("null-jigsaw-predicates.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        output = self.root / "null-jigsaw-predicates.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path),
                             json.dumps(rows[path.removeprefix("demo/")]).encode())

    def test_structure_spawn_override_preserves_modern_legacy_and_empty_pools(self):
        rows = data()
        path = "demo/worldgen/structure/town.json"
        overrides = {
            "monster": dict(bounding_box="piece", spawns=[
                dict(type="demo:bomber", weight=1, count=1),
                dict(type="minecraft:zombie", weight=(1 << 31) - 1,
                     count=dict(type="minecraft:uniform", min_inclusive=2, max_inclusive=3)),
                dict(type="minecraft:skeleton", weight=2, count=dict(min_inclusive=2)),
                dict(type="minecraft:spider", weight=3, count=dict(max_inclusive=3)),
                dict(type="minecraft:creeper", weight=4, minCount=2, max_count=3),
                dict(type="minecraft:slime", weight=5, min_count=1, maxCount=1),
                dict(type="minecraft:witch", weight=6),
                dict(type="minecraft:witch", weight=6, min_count=None, max_count=None, count=None),
            ]),
            "creature": dict(bounding_box="full", spawns=[]),
        }
        rows["worldgen/structure/town.json"]["spawn_overrides"] = overrides
        release = self.jar("structure-spawns.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        output = self.root / "structure-spawns.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path),
                             json.dumps(rows["worldgen/structure/town.json"]).encode())

    def test_unsupported_structure_spawn_overrides_require_review_before_staging(self):
        path = "demo/worldgen/structure/town.json"
        good = dict(type="minecraft:zombie", weight=1, count=1)
        invalid = [
            (None, "expected an object"),
            ({"demo:monster": dict(bounding_box="piece", spawns=[good])}, "unsupported structure spawn category"),
            ({"monster": dict(bounding_box="unknown", spawns=[good])}, "unsupported structure spawn bounding box"),
            ({"monster": dict(bounding_box="piece")}, "expected a list"),
        ]
        entries = [
            (dict(good, weight=0), "invalid structure spawn weight"),
            (dict(good, weight=True), "invalid structure spawn weight"),
            (dict(good, weight=1 << 31), "invalid structure spawn weight"),
            (dict(good, type=None), "invalid structure reference"),
            (dict(good, count=False), "expected an object"),
            (dict(good, count=1.5), "expected an object"),
            (dict(good, count=1 << 32), "invalid or excessive structure spawn count"),
            (dict(good, count=0), "invalid or excessive structure spawn count"),
            (dict(good, count=dict(min_inclusive=None)), "invalid or excessive structure spawn count"),
            (dict(good, count=dict(min_inclusive=3, max_inclusive=2)), "invalid or excessive structure spawn count"),
            (dict(good, count=dict(max_inclusive=1025)), "invalid or excessive structure spawn count"),
            (dict(good, count=dict(type="minecraft:weighted_list")), "unsupported structure spawn count provider"),
            (dict(good, count=dict(type="minecraft:constant", value=2)), "unsupported structure spawn count provider"),
            (dict(good, minCount=1), "ambiguous modern and legacy structure spawn count"),
            (dict(good, count=None, min_count=1, minCount=1), "ambiguous structure spawn count alias"),
            (dict(good, count=None, min_count=2), "invalid or excessive structure spawn count"),
            (dict(good, count=None, minCount=-1, maxCount=2), "invalid or excessive structure spawn count"),
        ]
        invalid += [({"monster": dict(bounding_box="piece", spawns=[entry])}, message)
                    for entry, message in entries]
        for overrides, message in invalid:
            with self.subTest(overrides=overrides):
                rows = data()
                rows["worldgen/structure/town.json"]["spawn_overrides"] = overrides
                release = self.jar("bad-structure-spawns.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(message, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-structure-spawns.zip", release, report, files)

    def test_direct_pool_feature_and_list_templates_keep_independent_paths(self):
        rows = data()
        pool_path = "demo/worldgen/template_pool/square.json"
        feature_path = "minecraft/worldgen/placed_feature/oak.json"
        feature = self.root / feature_path
        feature.parent.mkdir(parents=True)
        feature.write_bytes(b"{}")
        square = rows["worldgen/template_pool/square.json"]["elements"][0]
        single = square["element"]
        square["element"] = dict(element_type="minecraft:list_pool_element", projection="rigid",
                                 elements=[single, dict(element_type="minecraft:empty_pool_element")])
        rows["worldgen/template_pool/square.json"]["elements"].append(dict(
            weight=1, element=dict(element_type="minecraft:feature_pool_element",
                                   feature="minecraft:oak", projection="rigid")))
        release = self.jar("direct-feature.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertIn("demo/structure/square.nbt", row["resources"])
        self.assertIn(feature_path, row["engine"])
        output = self.root / "direct-feature.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + pool_path),
                             json.dumps(rows["worldgen/template_pool/square.json"]).encode())
            self.assertNotIn("data/" + feature_path, archive.namelist())

    def test_feature_nested_in_jigsaw_list_and_empty_list_require_review(self):
        rows = data()
        path = "demo/worldgen/template_pool/square.json"
        feature = self.root / "minecraft/worldgen/placed_feature/oak.json"
        feature.parent.mkdir(parents=True)
        feature.write_bytes(b"{}")
        single = rows["worldgen/template_pool/square.json"]["elements"][0]["element"]
        leaf = dict(element_type="minecraft:feature_pool_element", feature="minecraft:oak", projection="rigid")
        for children, problem in (
                ([], "empty Jigsaw list element"),
                ([single, leaf], "feature nested in Jigsaw list"),
                ([single, dict(element_type="minecraft:list_pool_element", projection="rigid", elements=[leaf])],
                 "feature nested in Jigsaw list")):
            with self.subTest(children=children):
                rows = data()
                rows["worldgen/template_pool/square.json"]["elements"][0]["element"] = dict(
                    element_type="minecraft:list_pool_element", projection="rigid", elements=children)
                release = self.jar("nested-feature.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(problem, row["review"][path])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "nested-feature.zip", release, report, files)

    def test_jigsaw_list_nesting_has_conservative_raw_admission_bound(self):
        pool_path = "demo/worldgen/template_pool/square.json"

        def wrapped_rows(depth):
            rows = data()
            square = rows["worldgen/template_pool/square.json"]["elements"][0]
            element = square["element"]
            for _ in range(depth):
                element = dict(element_type="minecraft:list_pool_element",
                               projection="rigid", elements=[element])
            square["element"] = element
            return rows

        for depth in (1, 32):
            with self.subTest(depth=depth):
                release = self.jar(f"bounded-list-{depth}.jar", wrapped_rows(depth))
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertIn("demo/structure/square.nbt", row["resources"])
                self.assertIn("demo/worldgen/processor_list/processors.json", row["resources"])
                output = self.root / f"bounded-list-{depth}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/" + pool_path), release.data[pool_path][1])

        # The deep shape also exceeds the native parser's normal JSON
        # container nesting; never certify or flatten it during import.
        for depth in (33, 70):
            with self.subTest(depth=depth):
                release = self.jar(f"deep-list-{depth}.jar", wrapped_rows(depth))
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("review Jigsaw list nesting limit", row["review"][pool_path])
                output = self.root / f"blocked-list-{depth}.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_structure_archive_stays_private_until_receipt_iteration_finishes(self):
        release = self.jar("atomic-stage.jar", data())
        report, files = structures.inspect(release)
        output = self.root / "atomic-stage.zip"
        templates = structures._template_members

        def partial(*args):
            for entry in templates(*args):
                self.assertFalse(output.exists())
                yield entry
                self.assertFalse(output.exists())
                raise ValueError("later template verification failed")

        with patch.object(structures, "_template_members", partial):
            with self.assertRaisesRegex(ValueError, "later template"):
                structures.stage(output, release, report, files)
        self.assertFalse(output.exists())
        self.assertFalse(list(self.root.glob(".structure-stage-*")))
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(set(archive.namelist()),
                             {"data/" + path for path in set(files) | set(report["templates"])})

    def test_structure_archive_publication_never_overwrites_a_destination_race(self):
        release = self.jar("atomic-race.jar", data())
        report, files = structures.inspect(release)
        output = self.root / "raced.zip"
        link = structures.os.link

        def appear(source, target):
            self.assertEqual(target, output)
            self.assertFalse(output.exists())
            with zipfile.ZipFile(source) as archive:
                self.assertIsNone(archive.testzip())
            output.write_bytes(b"concurrent owner")
            return link(source, target)

        with patch.object(structures.os, "link", appear):
            with self.assertRaises(FileExistsError):
                structures.stage(output, release, report, files)
        self.assertEqual(output.read_bytes(), b"concurrent owner")
        self.assertFalse(list(self.root.glob(".structure-stage-*")))
        with self.assertRaisesRegex(ValueError, "choose a new"):
            structures.stage(output, release, report, files)
        self.assertEqual(output.read_bytes(), b"concurrent owner")

    def test_reopened_template_names_remain_exact_and_unambiguous(self):
        # The original Release is verified once. Reopening a changed archive
        # may encounter duplicate or NUL-truncated names that getinfo hides.
        for malformed in (False, True):
            with self.subTest(malformed=malformed):
                rows = data()
                release = self.jar("reopen-template.jar", rows)
                report, files = structures.inspect(release)
                source_name = "data/demo/structure/inn.nbt"
                if malformed:
                    # Manufacture a ZIP name with a suffix NUL in both local
                    # and central directory headers; normal ZipInfo writing
                    # would already truncate it.
                    rows["structure/inn.nbtX"] = rows.pop("structure/inn.nbt")
                    self.jar("reopen-template.jar", rows)
                    raw = release.source_path.read_bytes()
                    old = (source_name + "X").encode()
                    self.assertEqual(raw.count(old), 2)
                    release.source_path.write_bytes(raw.replace(old, source_name.encode() + b"\x00"))
                else:
                    with self.assertWarns(UserWarning):
                        with zipfile.ZipFile(release.source_path, "a") as archive:
                            archive.writestr(source_name, rows["structure/inn.nbt"])
                for operation in (
                        lambda: structures.inspect(release),
                        lambda: list(structures.templates(release, report)),
                        lambda: structures.stage(self.root / "ambiguous-member.zip", release, report, files)):
                    with self.assertRaisesRegex(ValueError, "ambiguous selected template member"):
                        operation()
                self.assertFalse((self.root / "ambiguous-member.zip").exists())
                self.assertFalse(list(self.root.glob(".structure-stage-*")))

    def test_structure_loot_captures_named_predicates_at_native_condition_sites(self):
        rows = data()

        def ref(name):
            return {"condition": "minecraft:reference", "name": name}

        leaf = {"condition": "minecraft:random_chance", "chance": 1.0}
        engine = self.root / "minecraft/predicate/fixture.json"
        engine.parent.mkdir(parents=True)
        engine.write_bytes(json.dumps(leaf).encode())
        rows["predicate/root.json"] = [
            ref("demo:leaf"),
            {"condition": "minecraft:any_of",
             "terms": ["fixture", {"condition": "minecraft:inverted", "term": ref("demo:leaf")}]},
            {"condition": "minecraft:all_of", "terms": [ref("demo:leaf"), "fixture"]},
        ]
        rows["predicate/leaf.json"] = leaf
        rows["predicate/inline.json"] = "demo:leaf"
        rows["predicate/function.json"] = leaf
        inline = {"pools": [{"rolls": 1, "entries": [
            {"type": "minecraft:empty", "conditions": "demo:inline"}]}]}
        alternatives = {"type": "minecraft:alternatives", "conditions": [ref("demo:leaf")],
                        "children": [
                            {"type": "minecraft:item", "name": "minecraft:stone",
                             "modifier": {"function": "minecraft:set_count", "count": 1,
                                          "condition": "demo:function"},
                             "opaque_payload": {"conditions": "demo:not_referenced"}},
                            {"type": "minecraft:loot_table", "value": inline}]}
        rows["loot_tables/chests/inn.json"] = {
            "type": "minecraft:chest",
            "functions": [{"function": "minecraft:set_count", "count": 1,
                           "conditions": ref("demo:function")}],
            "pools": [{"rolls": 1, "conditions": "demo:root", "entries": [alternatives]}],
        }
        release = self.jar("loot-predicate-closure.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        expected = {"demo/predicate/" + name + ".json"
                    for name in ("root", "leaf", "inline", "function")}
        self.assertTrue(expected <= set(row["resources"]))
        self.assertIn("minecraft/predicate/fixture.json", row["engine"])
        self.assertFalse(any("not_referenced" in path for path in row["resources"]))
        output = self.root / "loot-predicate-closure.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            for path in expected:
                self.assertEqual(archive.read("data/" + path), files[path])

    def test_structure_loot_reviews_unsupported_effective_native_entry_kinds(self):
        path = "demo/loot_table/chests/inn.json"
        linked = "demo/loot_table/linked.json"

        def table(*values):
            return {"pools": [{"entries": list(values)}]}

        # Cover every actual native entry discriminator, its existing short
        # spellings and explicit precedence, without validating leaf payloads.
        valid = table(
            {"type": "minecraft:item", "name": "minecraft:stone"},
            {"type": "dynamic", "name": "minecraft:contents"},
            {"type": "minecraft:empty", "function": "demo:unknown",
             "opaque_payload": {"type": "demo:unknown"}},
            {"type": "alternatives", "children": [{"type": "empty"}]},
            {"type": "minecraft:group", "children": [{"type": "empty"}]},
            {"type": "sequence", "children": [{"type": "empty"}]},
            {"type": "minecraft:tag", "name": "minecraft:logs"},
            {"type": "loot_table", "name": "demo:linked"},
            {"function": "empty"},
            {"function": "loot_table", "value": table({"type": "empty"})},
        )
        rows = data()
        rows["loot_table/linked.json"] = {"pools": []}
        raw = json.dumps(valid, indent=2).encode() + b"\n"
        rows["loot_tables/chests/inn.json"] = raw
        release = self.jar("native-loot-entry-kind.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertIn(linked, row["resources"])
        output = self.root / "native-loot-entry-kind-valid.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path), raw)
            self.assertEqual(archive.read("data/" + linked), files[linked])

        for entry, kind in (
                ({"type": "demo:custom_entry"}, "demo:custom_entry"),
                ({"type": "minecraft:unknown"}, "unknown"),
                ({}, ""),
                ({"type": None, "function": "empty"}, ""),
                ({"type": "demo:custom_entry", "function": "empty"}, "demo:custom_entry"),
                ({"function": "demo:unknown"}, "demo:unknown"),
                ({"type": "minecraft:alternatives", "children": [
                    {"type": "empty"}, {"type": "demo:custom_entry"}]}, "demo:custom_entry"),
                ({"type": "minecraft:loot_table",
                  "value": table({"type": "demo:custom_entry"})}, "demo:custom_entry")):
            with self.subTest(entry=entry):
                rows = data()
                rows["loot_tables/chests/inn.json"] = table({"type": "empty"}, entry)
                release = self.jar("native-loot-entry-kind.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertEqual(row["review"][path], f"review unsupported native loot entry kind {kind!r}")
                rejected = self.root / "native-loot-entry-kind-rejected.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(rejected, release, report, files)
                self.assertFalse(rejected.exists())

    def test_structure_loot_reviews_implicit_named_entry_discriminators_only(self):
        path = "demo/loot_table/chests/inn.json"
        linked = "demo/loot_table/linked.json"
        diagnostic = "review implicit named loot table entry discriminator"
        # A condition discriminator is also a native named predicate lookup.
        predicate = self.root / "minecraft/predicate/loot_table.json"
        predicate.parent.mkdir(parents=True)
        predicate.write_bytes(b'{"condition":"minecraft:random_chance","chance":1.0}')
        builtin = self.root / "minecraft/loot_table/fixture.json"
        builtin.parent.mkdir(parents=True)
        builtin.write_bytes(b'{"pools":[]}')

        def table(entry):
            return {"pools": [{"entries": [entry]}]}

        for entry in (
                {"function": "minecraft:loot_table", "value": "demo:linked"},
                {"type": "minecraft:group", "children": [
                    {"function": "loot_table", "name": "demo:linked"}]},
                {"condition": "minecraft:loot_table", "value": "demo:linked"},
                {"condition": "loot_table", "function": "empty", "name": "demo:linked"},
                {"function": "loot_table", "value": "fixture", "name": {"pools": []}},
                {"type": "minecraft:loot_table", "value": table(
                    {"function": "loot_table", "name": "demo:linked"})}):
            with self.subTest(implicit=entry):
                rows = data()
                rows["loot_table/linked.json"] = {"pools": []}
                rows["loot_tables/chests/inn.json"] = table(entry)
                release = self.jar("implicit-loot-entry.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertEqual(row["review"][path], diagnostic)
                output = self.root / "implicit-loot-entry-rejected.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

        for ordinal, (entry, expected, engine) in enumerate((
                ({"type": "minecraft:loot_table", "value": "demo:linked",
                  "name": "demo:unselected", "function": "empty"}, True, False),
                ({"type": "loot_table", "name": "fixture"}, False, True),
                ({"type": "empty", "function": "loot_table", "value": "demo:unselected"},
                 False, False),
                ({"type": "empty", "opaque": {"function": "loot_table", "value": "demo:unselected"}},
                 False, False),
                ({"function": "loot_table", "value": table({"type": "empty"}),
                  "name": "demo:unselected"}, False, False))):
            with self.subTest(explicit_or_inline=entry):
                rows = data()
                rows["loot_table/linked.json"] = {"pools": []}
                raw = json.dumps(table(entry), indent=2).encode() + b"\n"
                rows["loot_tables/chests/inn.json"] = raw
                release = self.jar("implicit-loot-entry.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertEqual(linked in row["resources"], expected)
                self.assertEqual("minecraft/loot_table/fixture.json" in row["engine"], engine)
                self.assertNotIn("demo/loot_table/unselected.json", row["resources"])
                output = self.root / f"implicit-loot-entry-valid-{ordinal}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/" + path), raw)
                    self.assertEqual("data/" + linked in archive.namelist(), expected)

    def test_structure_loot_requires_entries_array_in_each_present_pool(self):
        path = "demo/loot_table/chests/inn.json"

        def inline(table):
            return {"pools": [{"entries": [{"type": "minecraft:loot_table", "value": table}]}]}

        for ordinal, table in enumerate((
                {}, {"pools": []}, {"pools": [{"entries": []}]},
                {"pools": [{"entries": [{"type": "minecraft:empty"}]}]},
                inline({}), inline({"pools": []}), inline({"pools": [{"entries": []}]}))):
            with self.subTest(valid=table):
                rows = data()
                # Preserve the exact authored raw bytes, not a rewritten empty pool.
                raw = json.dumps(table, indent=2).encode() + b"\n"
                rows["loot_tables/chests/inn.json"] = raw
                release = self.jar("loot-pool-required.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertIn(path, row["resources"])
                self.assertEqual(files[path], raw)
                output = self.root / f"loot-pool-valid-{ordinal}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/" + path), raw)

        for table, diagnostic in (
                ({"pools": [{}]}, "missing loot pool entries"),
                ({"pools": [{"entries": []}, {"rolls": 1}]}, "missing loot pool entries"),
                (inline({"pools": [{"rolls": 1}]}), "missing loot pool entries"),
                ({"pools": [{"entries": None}]}, "expected a list"),
                (inline({"pools": [{"entries": {}}]}), "expected a list")):
            with self.subTest(invalid=table):
                rows = data()
                rows["loot_tables/chests/inn.json"] = table
                release = self.jar("loot-pool-required.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertEqual(row["review"][path], diagnostic)
                output = self.root / "loot-pool-rejected.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_structure_loot_missing_or_cyclic_predicates_refuse_staging(self):
        rows = data()
        rows["loot_tables/chests/inn.json"]["pools"] = [
            {"rolls": 1, "conditions": "demo:parent", "entries": [{"type": "minecraft:empty"}]}]
        rows["predicate/parent.json"] = "demo:alpha"
        rows["predicate/alpha.json"] = {"condition": "minecraft:reference", "name": "demo:beta"}
        for cyclic in (False, True):
            with self.subTest(cyclic=cyclic):
                rows["predicate/beta.json"] = "demo:alpha" if cyclic else "demo:unavailable"
                release = self.jar("loot-predicate-review.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                if cyclic:
                    for name in ("parent", "alpha", "beta"):
                        self.assertIn("cyclic local loot predicate dependency",
                                      row["review"]["demo/predicate/" + name + ".json"])
                else:
                    self.assertEqual(row["review"]["demo/predicate/unavailable.json"], "missing definition")
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "loot-predicate-review.zip", release, report, files)

    def test_loot_predicate_depth_includes_named_file_chain_and_local_composite_prefix(self):
        # The native parser enters the first named predicate at depth 1.
        # Depth 127 is admissible; entry at 128, even in an otherwise
        # acyclic chain of individually valid files, is not.
        for count, prefix, excessive in ((127, False, False), (128, False, True), (127, True, True)):
            with self.subTest(count=count, prefix=prefix):
                rows = data()
                condition = "demo:p000"
                if prefix:
                    condition = {"condition": "minecraft:inverted", "term": condition}
                rows["loot_tables/chests/inn.json"]["pools"] = [
                    {"rolls": 1, "conditions": condition, "entries": [{"type": "minecraft:empty"}]}]
                for index in range(count):
                    rows[f"predicate/p{index:03d}.json"] = (
                        f"demo:p{index + 1:03d}" if index + 1 < count else
                        {"condition": "minecraft:random_chance", "chance": 1.0})
                release = self.jar("loot-predicate-weighted-depth.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                loot = "demo/loot_table/chests/inn.json"
                output = self.root / f"loot-depth-{count}-{prefix}.zip"
                if excessive:
                    self.assertIn("cumulative loot predicate nesting exceeds",
                                  row["review"][loot])
                    with self.assertRaisesRegex(ValueError, "unresolved"):
                        structures.stage(output, release, report, files)
                else:
                    self.assertNotIn("review", row)
                    structures.stage(output, release, report, files)
                self.assertEqual(output.exists(), not excessive)

    def test_loot_predicate_admission_reports_malformed_or_ambiguous_condition_shapes(self):
        for fields, problem in (
                ({"conditions": {"condition": "minecraft:reference"}}, "invalid structure reference"),
                ({"condition": "demo:alpha", "conditions": "demo:beta"}, "ambiguous loot condition fields"),
                ({"conditions": {"condition": "minecraft:all_of", "terms": "demo:alpha"}}, "expected a list")):
            with self.subTest(fields=fields):
                rows = data()
                rows["loot_tables/chests/inn.json"]["pools"] = [
                    dict(fields, rolls=1, entries=[{"type": "minecraft:empty"}])]
                release = self.jar("loot-condition-review.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(problem, row["review"]["demo/loot_table/chests/inn.json"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "loot-condition-review.zip", release, report, files)

        condition = "demo:leaf"
        for _ in range(structures.MAX_LOOT_CONDITION_DEPTH - 1):
            condition = {"condition": "minecraft:inverted", "term": condition}
        self.assertEqual(list(structures.predicate_dependencies(condition)),
                         [(structures.PREDICATE, "demo:leaf")])
        with self.assertRaisesRegex(ValueError, "nesting exceeds"):
            list(structures.predicate_dependencies({"condition": "minecraft:inverted", "term": condition}))

    def test_stage_refuses_missing_extra_or_changed_raw_json_and_closure_receipts(self):
        release = self.jar("receipts.jar", data())
        report, files = structures.inspect(release)
        path = "demo/worldgen/structure/town.json"
        extra = "demo/worldgen/structure/unselected.json"
        original = files[path]
        formatted = json.dumps(json.loads(original), indent=2).encode()
        self.assertNotEqual(formatted, original)
        self.assertEqual(report["json_raw_hashes"][path], hashlib.sha256(original).hexdigest())

        cases = [
            ({k: v for k, v in files.items() if k != path}, report, "JSON files do not match"),
            (dict(files, **{extra: original}), report, "JSON files do not match"),
            (dict(files, **{path: b"{}"}), report, "JSON changed before staging"),
            (dict(files, **{path: formatted}), report, "JSON changed before staging"),
        ]
        bad = json.loads(json.dumps(report))
        bad["json_raw_hashes"][path] = hashlib.sha256(b"{}").hexdigest()
        cases.append((dict(files, **{path: b"{}"}), bad, "JSON digest differs"))
        bad = json.loads(json.dumps(report))
        bad["json_raw_hashes"][path] = hashlib.sha256(formatted).hexdigest()
        cases.append((dict(files, **{path: formatted}), bad, "JSON differs from release"))
        bad = json.loads(json.dumps(report))
        bad["hashes"][extra] = report["hashes"][path]
        cases.append((files, bad, "closure does not match"))
        bad = json.loads(json.dumps(report))
        bad["sets"][0]["resources"].remove(path)
        cases.append((files, bad, "closure does not match"))
        bad = json.loads(json.dumps(report))
        bad["sets"][0]["templates"].clear()
        cases.append((files, bad, "invalid selected structure closure"))

        for index, (supplied, receipt, problem) in enumerate(cases):
            with self.subTest(problem=problem):
                output = self.root / f"bad-receipts-{index}.zip"
                with self.assertRaisesRegex(ValueError, problem):
                    structures.stage(output, release, receipt, supplied)
                self.assertFalse(output.exists())

        bad = json.loads(json.dumps(report))
        bad["templates"].clear()
        with self.assertRaisesRegex(ValueError, "closure does not match"):
            list(structures.templates(release, bad))
        self.assertTrue(list(structures.templates(release, report)))
        bad = json.loads(json.dumps(report))
        bad["engine_resources"].clear()
        with self.assertRaisesRegex(ValueError, "engine closure does not match"):
            list(structures.templates(release, bad))
        asset = self.root / "minecraft/worldgen/biome/plains.json"
        prior = asset.read_bytes()
        asset.write_bytes(b'{"changed":true}')
        with self.assertRaisesRegex(ValueError, "engine dependency changed before staging"):
            structures.stage(self.root / "changed-engine.zip", release, report, files)
        self.assertFalse((self.root / "changed-engine.zip").exists())
        asset.unlink()
        bad = json.loads(json.dumps(report))
        bad["engine_resources"]["minecraft/worldgen/biome/plains.json"] = None
        with self.assertRaisesRegex(ValueError, "engine dependency changed before staging"):
            list(structures.templates(release, bad))
        asset.write_bytes(prior)
        output = self.root / "valid-receipts.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path), original)

    def test_stage_does_not_trust_altered_template_report_over_release_receipt(self):
        rows = data()
        release = self.jar("template-receipts.jar", rows)
        report, files = structures.inspect(release)
        path = "demo/structure/inn.nbt"
        source_path = "data/" + path
        changed = template("demo:unknown_pool")
        self.assertNotEqual(changed, rows["structure/inn.nbt"])
        self.assertEqual(release.hashes["other", source_path],
                         hashlib.sha256(rows["structure/inn.nbt"]).hexdigest())

        # Replace the actual archive member without changing the Release
        # object or its earlier, independently captured member digest.
        rows["structure/inn.nbt"] = changed
        self.jar("template-receipts.jar", rows)
        bad = json.loads(json.dumps(report))
        bad["hashes"][path] = hashlib.sha256(changed).hexdigest()
        for index, receipt in enumerate((report, bad)):
            with self.subTest(index=index):
                with self.assertRaisesRegex(ValueError, "template changed before staging"):
                    list(structures.templates(release, receipt))
                output = self.root / f"changed-template-{index}.zip"
                with self.assertRaisesRegex(ValueError, "template changed before staging"):
                    structures.stage(output, release, receipt, files)
                self.assertFalse(output.exists())

    def test_stage_binds_local_port_json_bytes_without_changing_semantic_comparison(self):
        release = self.jar("port-receipts.jar", data())
        archive_report, archive_files = structures.inspect(release)
        port = self.root / "native"
        path = "demo/worldgen/structure/town.json"
        formatted = json.dumps(json.loads(archive_files[path]), indent=2).encode()
        for name, raw in archive_files.items():
            target = port / "resources/data" / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(formatted if name == path else raw)
        report, files = structures.inspect(release, port=port)
        self.assertEqual(report["definitions"], "port")
        self.assertEqual(report["hashes"][path], archive_report["hashes"][path])
        self.assertNotEqual(report["json_raw_hashes"][path], archive_report["json_raw_hashes"][path])
        with self.assertRaisesRegex(ValueError, "JSON changed before staging"):
            structures.stage(self.root / "wrong-port-bytes.zip", release, report, archive_files)
        self.assertFalse((self.root / "wrong-port-bytes.zip").exists())
        output = self.root / "valid-port-receipts.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + path), formatted)
        # Preserve the existing CLI --port workflow: templates only, no
        # local definitions copied into the separate source-assets archive.
        templates_only = self.root / "templates-only.zip"
        structures.stage(templates_only, release, report, {})
        with zipfile.ZipFile(templates_only) as archive:
            self.assertEqual(set(archive.namelist()),
                             {"data/" + path for path in report["templates"]})
        with self.assertRaisesRegex(ValueError, "JSON files do not match"):
            structures.stage(self.root / "partial-port.zip", release, report, {path: formatted})
        self.assertFalse((self.root / "partial-port.zip").exists())

    def test_palette_properties_and_single_nbt_compounds_preserve_exact_template_bytes(self):
        for name_key, property_key in (("id", "properties"), ("Name", "Properties")):
            with self.subTest(name_key=name_key, property_key=property_key):
                rows = data()
                raw = template_palette_metadata(
                    string(name_key, "minecraft:jigsaw") + compound_field(
                        property_key, string("orientation", "north_up")),
                    block_fields=(string("id", "minecraft:jigsaw") + string("pool", "demo:inn"),),
                    entity_fields=(string("id", "minecraft:chest_minecart") + string("LootTable", "demo:chests/inn"),))
                rows["structures/square.nbt"] = raw
                release = self.jar("palette-metadata.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertIn("demo/worldgen/template_pool/inn.json", row["resources"])
                self.assertIn("demo/loot_table/chests/inn.json", row["resources"])
                output = self.root / f"palette-metadata-{name_key}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

    def test_malformed_palette_property_and_duplicate_nbt_shapes_require_review(self):
        base = string("id", "minecraft:jigsaw")
        prop = string("orientation", "north_up")
        valid = compound_field("properties", prop)
        connector = string("id", "minecraft:jigsaw") + string("pool", "demo:inn")
        entity = string("id", "minecraft:chest_minecart")
        loot = string("LootTable", "demo:chests/inn")
        for palette, block_fields, entity_fields, reason in (
                (base + string("properties", "wrong"), (connector,), (),
                 "invalid or duplicate palette properties compound"),
                (base + compound_field("properties", b"\x03" + name("orientation") + struct.pack(">i", 1)),
                 (connector,), (), "invalid or duplicate palette property"),
                (base + compound_field("properties", prop + prop), (connector,), (),
                 "invalid or duplicate palette property"),
                (base + valid + compound_field("Properties", prop), (connector,), (),
                 "invalid or duplicate palette properties compound"),
                (base + valid, (connector, b""), (), "invalid or duplicate block/entity nbt compound"),
                (base + valid, (connector,), (entity, b""), "invalid or duplicate block/entity nbt compound"),
                (base + valid, (connector + loot + loot,), (), "invalid or duplicate LootTable field"),
                (base + valid, (connector,), (entity + loot + loot,), "invalid or duplicate LootTable field")):
            with self.subTest(reason=reason, palette=palette, block_fields=block_fields,
                              entity_fields=entity_fields):
                rows = data()
                rows["structures/square.nbt"] = template_palette_metadata(
                    palette, block_fields=block_fields, entity_fields=entity_fields)
                release = self.jar("bad-palette-metadata.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(reason, row["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "bad-palette-metadata.zip", release, report, files)

    def test_structure_entity_passengers_need_review_unless_explicitly_empty(self):
        palette = string("id", "minecraft:jigsaw")
        connector = string("pool", "demo:inn")
        entity = string("id", "minecraft:minecart")
        empty_lists = [compounds("Passengers"),
                       b"\x09" + name("Passengers") + struct.pack(">bi", 0, 0)]
        for index, passengers in enumerate(empty_lists):
            with self.subTest(index=index):
                rows = data()
                raw = template_palette_metadata(palette, block_fields=(connector,),
                                                entity_fields=(entity + passengers,))
                rows["structures/square.nbt"] = raw
                release = self.jar("empty-passengers.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertEqual(report["templates"]["demo/structure/square.nbt"]["entity"],
                                 ["minecraft:minecart"])
                output = self.root / f"empty-passengers-{index}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

        for passengers, reason in (
                (compounds("Passengers", string("id", "minecraft:pig")
                           + string("LootTable", "demo:chests/inn")),
                 "nonempty entity Passengers needs native behavior review"),
                (string("Passengers", "missing list"), "invalid or duplicate entity Passengers list"),
                (empty_lists[0] + empty_lists[1], "invalid or duplicate entity Passengers list")):
            with self.subTest(passengers=passengers):
                rows = data()
                rows["structures/square.nbt"] = template_palette_metadata(
                    palette, block_fields=(connector,), entity_fields=(entity + passengers,))
                release = self.jar("passenger-review.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn(reason, row["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "passenger-review.zip", release, report, files)

    def test_vault_nested_loot_uses_authored_id_or_any_palette_fallback_not_unrelated_config(self):
        def config(loot):
            return compound_field("config", string("loot_table", loot))

        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:vault", "minecraft:stone"],
            ["minecraft:jigsaw", "vault", "minecraft:vault", "minecraft:stone"],
        ]
        block_fields = [
            (0, string("pool", "demo:inn")),
            (1, config("demo:chests/vault_fallback")),  # No id, second palette is vault.
            (2, config("demo:chests/vault_authored") + string("id", "minecraft:vault")),
            # Authored NBT id is the runtime factory input, even when the
            # raw palette is not a vault (e.g. a later processor may replace it).
            (3, config("demo:chests/vault_explicit_nonpalette") + string("id", "minecraft:vault")),
            (3, string("config", "unrelated malformed shape")),  # Not a vault.
            (3, config("demo:not_a_vault")),
            (2, config("demo:overridden_non_vault") + string("id", "minecraft:barrel")),
            (2, compound_field("config", b"")),  # Native default reward.
            (2, None),  # No authored block entity data.
        ]
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, block_fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                rows["loot_tables/chests/vault_fallback.json"] = dict(type="minecraft:chest", pools=[])
                rows["loot_tables/chests/vault_explicit_nonpalette.json"] = dict(type="minecraft:chest", pools=[])
                rows["loot_tables/chests/vault_authored.json"] = {
                    "type": "minecraft:chest", "pools": [
                        {"rolls": 1, "conditions": "demo:vault_rule",
                         "entries": [{"type": "minecraft:empty"}]}]}
                rows["predicate/vault_rule.json"] = {"condition": "minecraft:random_chance", "chance": 1.0}
                release = self.jar("vault-config.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertEqual(report["templates"]["demo/structure/square.nbt"]["loot"],
                                 ["demo:chests/vault_authored", "demo:chests/vault_explicit_nonpalette",
                                  "demo:chests/vault_fallback"])
                expected = {"demo/loot_table/chests/vault_authored.json",
                            "demo/loot_table/chests/vault_explicit_nonpalette.json",
                            "demo/loot_table/chests/vault_fallback.json",
                            "demo/predicate/vault_rule.json"}
                self.assertTrue(expected <= set(row["resources"]))
                output = self.root / f"vault-config-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)
                    for path in expected:
                        self.assertEqual(archive.read("data/" + path), files[path])

    def test_invalid_vault_reward_config_and_missing_custom_loot_require_review(self):
        loot = string("loot_table", "demo:chests/reward")
        invalid = [
            string("config", "wrong"),
            compound_field("config", b"") + compound_field("config", loot),
            compound_field("config", loot + loot),
            compound_field("config", b"\x03" + name("loot_table") + struct.pack(">i", 1)),
            compound_field("config", string("loot_table", "")),
        ]
        for index, config in enumerate(invalid):
            for authored in (False, True):
                with self.subTest(index=index, authored=authored):
                    rows = data()
                    fields = config + (string("id", "minecraft:vault") if authored else b"")
                    rows["structures/square.nbt"] = template_block_data(
                        [["minecraft:jigsaw", "minecraft:vault"]],
                        [(0, string("pool", "demo:inn")), (1, fields)],
                        palette_last=True, nbt_first=True)
                    release = self.jar("invalid-vault-config.jar", rows)
                    report, files = structures.inspect(release)
                    row, = report["sets"]
                    self.assertIn("invalid or duplicate vault config loot_table",
                                  row["review"]["demo/structure/square.nbt"])
                    with self.assertRaisesRegex(ValueError, "unresolved"):
                        structures.stage(self.root / "invalid-vault-config.zip", release, report, files)
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:vault"]],
            [(0, string("pool", "demo:inn")), (1, compound_field("config", loot))])
        release = self.jar("missing-vault-loot.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertEqual(row["review"]["demo/loot_table/chests/reward.json"], "missing definition")
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "missing-vault-loot.zip", release, report, files)

    def test_trial_spawner_inline_reward_tables_follow_typed_config_and_palette_fallback(self):
        def reward(table, weight=None):
            return string("data", table) + (
                b"\x03" + name("weight") + struct.pack(">i", weight) if weight is not None else b"")

        def mode(field, *rewards, items=None):
            data = compounds("loot_tables_to_eject", *rewards)
            if items is not None:
                data += string("items_to_drop_when_ominous", items)
            return compound_field(field, data)

        normal = mode("normal_config", reward("demo:trial_a", (1 << 31) - 2), reward("demo:trial_b"))
        ominous = mode("ominous_config", reward("demo:trial_c", 2), items="demo:trial_items")
        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:trial_spawner", "minecraft:stone"],
            ["minecraft:jigsaw", "trial_spawner", "minecraft:trial_spawner", "minecraft:stone"],
        ]
        block_fields = [
            (0, string("pool", "demo:inn")),
            (1, normal + ominous),
            (3, mode("normal_config", reward("demo:trial_explicit")) + string("id", "minecraft:trial_spawner")),
            (3, string("normal_config", "unrelated invalid syntax!")),
            (2, mode("normal_config", reward("demo:not_trial")) + string("id", "minecraft:barrel")),
            # String registry modes bind the pinned generated registry.
            (2, string("normal_config", "minecraft:trial_chamber/breeze/normal")),
            (2, string("key", "minecraft:trial_chamber/breeze")),
            (2, string("config", "trial_chamber/breeze")),
            (2, mode("normal_config")),
            (2, None),
        ]
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, block_fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                rewards = ("trial_a", "trial_b", "trial_c", "trial_items", "trial_explicit")
                for key in rewards:
                    rows[f"loot_tables/{key}.json"] = dict(type="minecraft:chest", pools=[])
                release = self.jar("trial-inline-rewards.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                self.assertEqual(report["templates"]["demo/structure/square.nbt"]["loot"],
                                 sorted("demo:" + key for key in rewards))
                expected = {"demo/loot_table/" + key + ".json" for key in rewards}
                self.assertTrue(expected <= set(row["resources"]))
                output = self.root / f"trial-inline-rewards-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)
                    for path in expected:
                        self.assertEqual(archive.read("data/" + path), files[path])

    def test_trial_inline_reward_invalid_weights_shapes_and_named_mix_require_review(self):
        reward_data = string("data", "demo:reward")

        def weight(n):
            return b"\x03" + name("weight") + struct.pack(">i", n)

        def mode(*entries):
            return compound_field("normal_config", compounds("loot_tables_to_eject", *entries))

        invalid = [
            mode(reward_data + weight(0)),
            mode(reward_data + weight(-1)),
            mode(reward_data + weight((1 << 31) - 1), reward_data + weight(1)),
            mode(reward_data + string("weight", "wrong")),
            mode(weight(1)),
            mode(reward_data + reward_data),
            compound_field("normal_config", b"\x09" + name("loot_tables_to_eject")
                           + struct.pack(">bi", 8, 1) + name("demo:reward")),
            compound_field("normal_config", string("items_to_drop_when_ominous", "")),
            mode(reward_data) + mode(reward_data),
            mode(reward_data) + string("key", "minecraft:trial_chamber/breeze"),
            mode(reward_data) + string("config", "minecraft:trial_chamber/breeze"),
            mode(reward_data) + compound_field("config", string("loot_table", "demo:other")),
            b"\x03" + name("config") + struct.pack(">i", 2),
        ]
        for index, fields in enumerate(invalid):
            with self.subTest(index=index):
                rows = data()
                rows["structures/square.nbt"] = template_block_data(
                    [["minecraft:jigsaw", "minecraft:trial_spawner"]],
                    [(0, string("pool", "demo:inn")), (1, fields)],
                    palette_last=True, nbt_first=True)
                release = self.jar("trial-reward-review.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertIn("malformed or ambiguous trial spawner loot configuration",
                              row["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "trial-reward-review.zip", release, report, files)
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")), (1, mode(reward_data))])
        release = self.jar("missing-trial-reward.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertEqual(row["review"]["demo/loot_table/reward.json"], "missing definition")
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "missing-trial-reward.zip", release, report, files)

    def test_trial_spawner_selected_saved_state_and_spawn_equipment_follow_loot_tables(self):
        def weight(value):
            return b"\x03" + name("weight") + struct.pack(">i", value)

        def spawn(table=None, entity_payload=b"", equipment_extra=b""):
            body = compound_field("entity", string("id", "minecraft:zombie") + entity_payload)
            if table is not None or equipment_extra:
                field = string("loot_table", table) if table is not None else b""
                body += compound_field("equipment", field + equipment_extra)
            return body

        def entry(table=None, value=None):
            return compound_field("data", spawn(table)) + (weight(value) if value is not None else b"")

        def mode(field, *entries):
            return compound_field(field, compounds("spawn_potentials", *entries))

        direct = (string("ejecting_loot_table", "demo:eject_direct")
                  + compound_field("spawn_data", spawn("demo:equipment_direct")))
        nested = compound_field("spawner_data",
                                string("ejecting_loot_table", "demo:eject_nested")
                                + compound_field("spawn_data", spawn("demo:equipment_nested")))
        ignored = (string("ejecting_loot_table", "demo:missing_ignored")
                   + string("spawn_data", "invalid ignored top-level state"))
        normal = mode("normal_config", entry("demo:equipment_a", (1 << 31) - 3),
                      entry("demo:equipment_b"), entry())
        ominous = mode("ominous_config", entry("demo:equipment_c", 2))
        entity_only = compound_field("spawn_data",
                                     spawn(entity_payload=compound_field(
                                         "equipment", string("loot_table", "demo:ignored_entity_data"))))
        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:trial_spawner", "minecraft:stone"],
            ["minecraft:jigsaw", "trial_spawner", "minecraft:trial_spawner", "minecraft:stone"],
        ]
        block_fields = [
            (0, string("pool", "demo:inn")),
            (1, normal + ominous + direct),
            (3, nested + ignored + string("id", "minecraft:trial_spawner")),
            (2, ignored + compound_field("spawner_data", b"")),
            (2, entity_only),
            (2, string("key", "minecraft:trial_chamber/breeze") + direct),
            (2, string("spawner_data", "malformed") + string("id", "minecraft:barrel")),
            (3, string("spawn_data", "unrelated malformed payload")),
        ]
        expected_keys = ("eject_direct", "equipment_direct", "eject_nested", "equipment_nested",
                         "equipment_a", "equipment_b", "equipment_c")
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, block_fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                for key in expected_keys:
                    rows[f"loot_tables/{key}.json"] = dict(type="minecraft:chest", pools=[])
                release = self.jar("trial-spawn-loot.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                self.assertEqual(report["templates"]["demo/structure/square.nbt"]["loot"],
                                 sorted("demo:" + key for key in expected_keys))
                expected = {"demo/loot_table/" + key + ".json" for key in expected_keys}
                self.assertTrue(expected <= set(root["resources"]))
                output = self.root / f"trial-spawn-loot-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)
                    for path in expected:
                        self.assertEqual(archive.read("data/" + path), files[path])

    def test_trial_spawner_selected_state_and_equipment_refuse_malformed_or_missing_data(self):
        def weight(value):
            return b"\x03" + name("weight") + struct.pack(">i", value)

        def equipped(fields):
            return compound_field("equipment", fields) + compound_field(
                "entity", string("id", "minecraft:zombie"))

        def mode(*entries):
            return compound_field("normal_config", compounds("spawn_potentials", *entries))

        table = string("loot_table", "demo:equipment")
        spawn = compound_field("data", equipped(table))
        invalid = [
            mode(spawn + weight(0)),
            mode(spawn + weight(-1)),
            mode(spawn + weight((1 << 31) - 1), spawn),
            mode(spawn + string("weight", "invalid")),
            mode(weight(1)),
            mode(string("data", "wrong tag")),
            mode(compound_field("data", equipped(table + table))),
            mode(compound_field("data", string("equipment", "not a compound"))),
            mode(compound_field("data", equipped(string("loot_table", "")))),
            string("ejecting_loot_table", ""),
            string("ejecting_loot_table", "demo:table") * 2,
            string("spawn_data", "wrong tag"),
            compound_field("spawn_data", equipped(table + table)),
            compound_field("spawner_data", string("ejecting_loot_table", "")),
            compound_field("spawner_data", b"") * 2,
            string("spawner_data", "not a compound"),
        ]
        for index, fields in enumerate(invalid):
            with self.subTest(index=index):
                rows = data()
                rows["structures/square.nbt"] = template_block_data(
                    [["minecraft:jigsaw", "minecraft:trial_spawner"]],
                    [(0, string("pool", "demo:inn")), (1, fields)],
                    palette_last=True, nbt_first=True)
                release = self.jar("trial-spawn-review.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertIn("malformed or ambiguous trial spawner loot configuration",
                              root["review"]["demo/structure/square.nbt"])
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(self.root / "trial-spawn-review.zip", release, report, files)
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, compound_field("spawner_data", string("ejecting_loot_table", "demo:missing_eject")
                                + compound_field("spawn_data", equipped(string("loot_table", "demo:missing_equipment")))))])
        release = self.jar("missing-trial-state-loot.jar", rows)
        report, files = structures.inspect(release)
        root, = report["sets"]
        self.assertEqual(root["review"]["demo/loot_table/missing_eject.json"], "missing definition")
        self.assertEqual(root["review"]["demo/loot_table/missing_equipment.json"], "missing definition")
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "missing-trial-state-loot.zip", release, report, files)

    def test_trial_spawner_selected_spawn_identities_bind_pinned_registry(self):
        def target(entity, logical=None):
            body = string("id", entity)
            if logical is not None:
                body += string("pumpkin:custom_spawn_kind", logical)
            return compound_field("entity", body)

        def mode(field, *targets):
            return compound_field(field, compounds("spawn_potentials",
                                                   *(compound_field("data", value) for value in targets)))

        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:trial_spawner", "minecraft:stone"],
            ["minecraft:jigsaw", "trial_spawner", "minecraft:trial_spawner", "minecraft:stone"],
        ]
        fields = [
            (0, string("pool", "demo:inn")),
            (1, mode("normal_config", target("minecraft:zombie"), string("id", "skeleton"))
                + mode("ominous_config", target("minecraft:breeze"), target("spider", "demo:guard"))),
            (2, compound_field("spawn_data", target("minecraft:husk") + string("id", "husk"))),
            (2, compound_field("spawn_data", compound_field("entity",
                                string("pumpkin:custom_spawn_kind", "demo:watcher"))
                               + string("id", "cave_spider"))),
            (3, compound_field("spawner_data", compound_field("spawn_data", target("minecraft:slime")))
                + compound_field("spawn_data", target("demo:ignored_top_state"))
                + string("id", "minecraft:trial_spawner")),
            (2, compound_field("spawn_data", target("demo:ignored_empty_nested"))
                + compound_field("spawner_data", b"")),
            (2, compound_field("spawn_data", target("demo:ignored_foreign_id"))
                + string("id", "minecraft:barrel")),
            (3, compound_field("spawn_data", b"")),
            (2, string("key", "minecraft:trial_chamber/breeze")),
            (2, mode("normal_config")),
        ]
        wanted = sorted("minecraft:" + value for value in (
            "zombie", "skeleton", "breeze", "spider", "husk", "cave_spider", "slime"))
        registry = structures.ASSETS / "entities.json"
        digest = hashlib.sha256(registry.read_bytes()).hexdigest()
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                release = self.jar(f"trial-spawn-identity-{palette_last}.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                metadata = report["templates"]["demo/structure/square.nbt"]
                self.assertEqual(metadata["trial_spawner_entity"], wanted)
                self.assertEqual(metadata["trial_spawner_kind"], ["demo:guard", "demo:watcher"])
                self.assertIn(structures.NATIVE_ENTITY_REGISTRY, root["engine"])
                self.assertEqual(report["engine_resources"][structures.NATIVE_ENTITY_REGISTRY], digest)
                output = self.root / f"trial-spawn-identity-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

    def test_trial_spawner_unknown_and_ambiguous_spawn_identities_require_review(self):
        def saved(fields):
            return compound_field("spawn_data", fields)

        def target(entity, extra=b""):
            return compound_field("entity", string("id", entity) + extra)

        def mode(fields):
            return compound_field("normal_config", compounds(
                "spawn_potentials", compound_field("data", fields)))

        malformed = [
            saved(b""),
            saved(compound_field("entity", b"")),
            saved(string("id", "")),
            saved(b"\x03" + name("id") + struct.pack(">i", 3)),
            saved(string("id", "zombie") * 2),
            saved(target("zombie") * 2),
            saved(target("zombie") + string("id", "skeleton")),
            saved(target("zombie", string("id", "zombie"))),
            saved(string("entity", "not a compound") + string("id", "zombie")),
            saved(target("zombie", string("pumpkin:custom_spawn_kind", "demo:guard") * 2)),
            saved(compound_field("entity", string("pumpkin:custom_spawn_kind", "demo:guard"))),
            mode(b""),
            mode(target("zombie") + string("id", "skeleton")),
            compound_field("spawner_data", saved(b"")),
        ]
        cases = [(fields, "invalid or missing trial spawner entity identity") for fields in malformed]
        cases += [(saved(target(unknown)), "trial spawner physical entity not in pinned engine registry")
                  for unknown in ("demo:custom", "minecraft:invented_actor")]
        cases.append((mode(string("id", "demo:unknown")),
                      "trial spawner physical entity not in pinned engine registry"))
        rows = data()
        for index, (fields, _) in enumerate(cases):
            member = f"trial_identity_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:trial_spawner"]], [(0, fields)], palette_last=True, nbt_first=True)
        release = self.jar("trial-identity-review.jar", rows)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/trial_identity_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(cases))
        for index, (_, reason) in enumerate(cases):
            with self.subTest(index=index):
                member = f"trial_identity_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                self.assertIn(reason, root["review"][f"demo/structure/{member}.nbt"])
        output = self.root / "trial-identity-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_trial_spawner_pinned_entity_registry_is_a_staged_dependency(self):
        raw_registry = (structures.ASSETS / "entities.json").read_bytes()
        registry = self.root / "engine-assets/entities.json"
        registry.parent.mkdir()
        registry.write_bytes(raw_registry)
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, compound_field("spawn_data", string("id", "minecraft:breeze")))])
        release = self.jar("trial-spawner-registry.jar", rows)
        with patch.object(structures, "ASSETS", registry.parent):
            report, files = structures.inspect(release)
            root, = report["sets"]
            self.assertNotIn("review", root)
            output = self.root / "trial-spawner-registry.zip"
            registry.write_bytes(raw_registry + b"\n")
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(output, release, report, files)
            self.assertFalse(output.exists())
            registry.write_bytes(raw_registry)
            structures.stage(output, release, report, files)
            self.assertTrue(output.is_file())

    def test_trial_spawner_named_modes_bind_actual_generated_registry(self):
        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:trial_spawner", "minecraft:stone"],
            ["minecraft:jigsaw", "trial_spawner", "minecraft:trial_spawner", "minecraft:stone"],
        ]
        fields = [
            (0, string("pool", "demo:inn")),
            (1, string("normal_config", "minecraft:trial_chamber/breeze/normal")
                + string("ominous_config", "trial_chamber/melee/zombie")),
            (2, string("key", "minecraft:trial_chamber/breeze")),
            (2, string("config", "trial_chamber/melee/husk")),
            # Native looks up an exact mode before its role-specific fallback.
            (2, string("normal_config", "minecraft:trial_chamber/breeze/ominous")),
            (3, string("ominous_config", "minecraft:trial_chamber/ranged/skeleton/normal")
                + string("id", "minecraft:trial_spawner")),
            (2, string("key", "demo:ignored") + string("id", "minecraft:barrel")),
            (3, string("normal_config", "demo:unrelated")),
        ]
        registry = structures.ASSETS.parent / "crates/pumpkin-data/src/generated/trial_spawner.rs"
        digest = hashlib.sha256(registry.read_bytes()).hexdigest()
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                release = self.jar(f"named-trial-spawner-{palette_last}.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                metadata = report["templates"]["demo/structure/square.nbt"]
                self.assertEqual(metadata["trial_full_config"],
                                 ["minecraft:trial_chamber/breeze", "trial_chamber/melee/husk"])
                self.assertEqual(metadata["trial_normal_config"], [
                    "minecraft:trial_chamber/breeze/normal", "minecraft:trial_chamber/breeze/ominous"])
                self.assertEqual(metadata["trial_ominous_config"], [
                    "minecraft:trial_chamber/ranged/skeleton/normal", "trial_chamber/melee/zombie"])
                self.assertIn(structures.NATIVE_TRIAL_REGISTRY, root["engine"])
                self.assertEqual(report["engine_resources"][structures.NATIVE_TRIAL_REGISTRY], digest)
                output = self.root / f"named-trial-spawner-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)
                    self.assertNotIn("data/" + structures.NATIVE_TRIAL_REGISTRY, archive.namelist())

    def test_trial_spawner_unknown_named_config_and_source_override_require_review(self):
        cases = [
            (string("key", "demo:custom"), "named config not in pinned engine registry"),
            (string("config", "minecraft:trial_chamber/unknown"), "full config not in pinned engine registry"),
            (string("key", "minecraft:trial_chamber/breeze/normal"), "full config not in pinned engine registry"),
            (string("normal_config", "minecraft:trial_chamber/unknown"), "named mode not in pinned engine registry"),
            (string("ominous_config", "demo:custom"), "named config not in pinned engine registry"),
            (string("key", "minecraft:trial_chamber/breeze") + string("normal_config", "demo:custom"),
             "malformed or ambiguous trial spawner loot configuration"),
            (string("normal_config", "minecraft:trial_chamber/melee/husk/normal"),
             "config override needs native registry support"),
            (string("config", "minecraft:trial_chamber/melee/husk"),
             "config override needs native registry support"),
        ]
        rows = data()
        # The actual generated native resolver cannot load even a source
        # override of a recognized static ID. Do not silently use defaults.
        rows["trial_spawner/custom.json"] = dict(spawn_range=9)
        for index, (fields, _) in enumerate(cases):
            member = f"named_trial_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:trial_spawner"]], [(0, fields)], palette_last=True, nbt_first=True)
        path = self.root / "named-trial-review.jar"
        with zipfile.ZipFile(path, "w") as archive:
            for key, value in rows.items():
                archive.writestr("data/demo/" + key, value if isinstance(value, bytes) else json.dumps(value))
            archive.writestr("data/minecraft/trial_spawner/trial_chamber/melee/husk/normal.json",
                             json.dumps(dict(spawn_range=7)))
        release = Release(path, normalize=False)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/named_trial_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(cases))
        for index, (_, reason) in enumerate(cases):
            with self.subTest(index=index):
                member = f"named_trial_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                self.assertIn(reason, root["review"][f"demo/structure/{member}.nbt"])
        output = self.root / "named-trial-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_trial_named_generated_registry_read_is_bounded_and_staging_revalidates(self):
        relative = Path("crates/pumpkin-data/src/generated/trial_spawner.rs")
        raw = (structures.ASSETS.parent / relative).read_bytes()
        fake = self.root / "engine"
        assets = fake / "assets"
        assets.mkdir(parents=True)
        registry = fake / relative
        registry.parent.mkdir(parents=True)
        native_path = Path("crates/pumpkin-core/src/block/entities/trial_spawner.rs")
        native = fake / native_path
        native.parent.mkdir(parents=True)
        native.write_bytes((structures.ASSETS.parent / native_path).read_bytes())
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, string("key", "minecraft:trial_chamber/breeze"))])
        release = self.jar("named-trial-receipt.jar", rows)
        with patch.object(structures, "ASSETS", assets):
            missing, _ = structures.inspect(release)
            self.assertIn("unavailable pinned engine trial spawner registry",
                          missing["sets"][0]["review"]["demo/structure/square.nbt"])
            registry.write_bytes(raw)
            report, files = structures.inspect(release)
            self.assertNotIn("review", report["sets"][0])
            full, modes, digest = structures.native_trial_registry()
            self.assertIn("trial_chamber/breeze", full)
            self.assertIn("trial_chamber/breeze/normal", modes)
            self.assertIn("trial_chamber/breeze/ominous", modes)
            self.assertEqual(digest, hashlib.sha256(raw).hexdigest())
            alternate = other_newlines(raw)
            registry.write_bytes(alternate)
            self.assertEqual(structures.native_trial_registry(),
                             (full, modes, hashlib.sha256(alternate).hexdigest()))
            output = self.root / "named-trial-receipt.zip"
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(output, release, report, files)
            self.assertFalse(output.exists())
            # A new shape in the actual match table is not guessed or ignored.
            marker = b'"minecraft:trial_chamber/breeze/normal"'
            self.assertIn(marker, raw)
            # Well-shaped but inconsistent enum and mode mappings are
            # dangerous too: their lookup names do not describe the same
            # actual native config constants or override paths.
            mutations = [
                (marker, b'"minecraft:trial_chamber/breeze/wrong"'),
                (b"Some(Self::Breeze)", b"Some(Self::MeleeHusk)"),
                (b'Self::Breeze => "trial_chamber/breeze"',
                 b'Self::Breeze => "trial_chamber/melee/husk"'),
                (b"Self::Breeze => &TRIAL_CHAMBER_BREEZE_NORMAL",
                 b"Self::Breeze => &TRIAL_CHAMBER_MELEE_HUSK_NORMAL"),
                (b"Self::Breeze => &TRIAL_CHAMBER_BREEZE_OMINOUS",
                 b"Self::Breeze => &TRIAL_CHAMBER_MELEE_HUSK_OMINOUS"),
            ]
            for before, after in mutations:
                with self.subTest(before=before):
                    self.assertIn(before, raw)
                    registry.write_bytes(raw.replace(before, after, 1))
                    malformed, _ = structures.inspect(release)
                    self.assertIn("invalid pinned engine trial spawner registry",
                                  malformed["sets"][0]["review"]["demo/structure/square.nbt"])
            registry.write_bytes(raw)
            structures.stage(output, release, report, files)
            self.assertTrue(output.is_file())

    def test_named_trial_configs_stage_only_actual_source_loot_overrides_for_selected_roles(self):
        equipment = "equipment/trial_chamber_melee"
        reward = "spawners/ominous/trial_chamber/key"
        fallback = "spawners/trial_chamber/items_to_drop_when_ominous"
        unused = "equipment/trial_chamber_ranged"
        missing_builtin = "spawners/ominous/trial_chamber/consumables"
        cases = [
            ("full", string("key", "minecraft:trial_chamber/melee/husk"),
             {equipment, reward, fallback}),
            ("normal_exact_ominous", string("normal_config", "minecraft:trial_chamber/melee/husk/ominous"),
             {equipment, reward}),
            ("ominous_exact_normal", string("ominous_config", "minecraft:trial_chamber/breeze/normal"),
             {fallback}),
            ("normal_only", string("normal_config", "minecraft:trial_chamber/breeze/normal"),
             set()),
        ]
        rows = data()
        for member, fields, _ in cases:
            member = "named_loot_" + member
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:trial_spawner"]], [(0, fields)], palette_last=True, nbt_first=True)
        # A real selected override has its own nested predicate dependency.
        rows["predicate/loot_gate.json"] = dict(condition="minecraft:random_chance", chance=1.0)
        overrides = {
            equipment: dict(type="minecraft:chest", pools=[]),
            reward: dict(type="minecraft:chest", pools=[
                dict(rolls=1, conditions=[dict(condition="minecraft:reference", name="demo:loot_gate")],
                     entries=[dict(type="minecraft:item", name="minecraft:stone")])]),
            fallback: dict(type="minecraft:chest", pools=[]),
            unused: dict(type="minecraft:chest", pools=[]),
        }
        path = self.root / "named-trial-loot-overrides.jar"
        with zipfile.ZipFile(path, "w") as archive:
            for key, value in rows.items():
                archive.writestr("data/demo/" + key, value if isinstance(value, bytes) else json.dumps(value))
            for name, value in overrides.items():
                archive.writestr("data/minecraft/loot_table/" + name + ".json", json.dumps(value))
        release = Release(path, normalize=False)
        report, files = structures.inspect(release, patterns=("demo/worldgen/structure_set/named_loot_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        for member, _, wanted in cases:
            with self.subTest(member=member):
                key = "named_loot_" + member
                root = roots[f"demo/worldgen/structure_set/{key}.json"]
                self.assertNotIn("review", root)
                metadata = report["templates"][f"demo/structure/{key}.nbt"]
                self.assertEqual(metadata.get("trial_named_loot_overrides", []),
                                 sorted("minecraft:" + path for path in wanted))
                actual = {name for name in root["resources"] if name.startswith("minecraft/loot_table/")}
                self.assertEqual(actual, {"minecraft/loot_table/" + path + ".json" for path in wanted})
                self.assertEqual("demo/predicate/loot_gate.json" in root["resources"], reward in wanted)
                self.assertIn(structures.NATIVE_TRIAL_REGISTRY, root["engine"])
                self.assertEqual(structures.NATIVE_TRIAL_DEFAULT_LOOT in root["engine"], fallback in wanted)
        output = self.root / "named-trial-loot-overrides.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            for name in (equipment, reward, fallback):
                member = "minecraft/loot_table/" + name + ".json"
                self.assertEqual(archive.read("data/" + member), files[member])
            self.assertNotIn("data/minecraft/loot_table/" + unused + ".json", archive.namelist())
            self.assertNotIn("data/minecraft/loot_table/" + missing_builtin + ".json", archive.namelist())
            self.assertIn("data/demo/predicate/loot_gate.json", archive.namelist())

    def test_named_trial_present_malformed_loot_override_cannot_fall_through(self):
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, string("key", "minecraft:trial_chamber/melee/husk"))])
        path = self.root / "named-trial-malformed-override.jar"
        target = "minecraft/loot_table/equipment/trial_chamber_melee.json"
        with zipfile.ZipFile(path, "w") as archive:
            for key, value in rows.items():
                archive.writestr("data/demo/" + key, value if isinstance(value, bytes) else json.dumps(value))
            archive.writestr("data/" + target, b"{invalid")
        release = Release(path, normalize=False)
        report, files = structures.inspect(release)
        root, = report["sets"]
        self.assertIn(target, root["review"])
        output = self.root / "named-trial-malformed-override.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_named_trial_loot_closure_uses_local_override_and_refuses_removed_source(self):
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, string("key", "minecraft:trial_chamber/melee/husk"))])
        release = self.jar("named-trial-local-original.jar", rows)
        port = self.root / "port"
        for member, (_, raw) in release.data.items():
            target = port / "resources/data" / member
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(raw)
        override = "minecraft/loot_table/equipment/trial_chamber_melee.json"
        target = port / "resources/data" / override
        target.parent.mkdir(parents=True)
        local = b'{"type":"minecraft:chest", "pools":[]}\n'
        target.write_bytes(local)
        report, files = structures.inspect(release, port=port)
        root, = report["sets"]
        self.assertNotIn("review", root)
        self.assertIn(override, root["resources"])
        self.assertEqual(files[override], local)
        output = self.root / "named-trial-local-loot.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/" + override), local)

        with_source = self.root / "named-trial-source-loot.jar"
        with zipfile.ZipFile(with_source, "w") as archive:
            for key, value in rows.items():
                archive.writestr("data/demo/" + key, value if isinstance(value, bytes) else json.dumps(value))
            archive.writestr("data/" + override, local)
        source = Release(with_source, normalize=False)
        target.unlink()
        missing, _ = structures.inspect(source, port=port)
        root, = missing["sets"]
        self.assertEqual(root["review"][override], "missing definition")
        self.assertNotIn(override, root["engine"])

    def test_named_trial_default_ominous_loot_key_is_read_from_pinned_native_source(self):
        relative = Path("crates/pumpkin-data/src/generated/trial_spawner.rs")
        native_relative = Path("crates/pumpkin-core/src/block/entities/trial_spawner.rs")
        generated = (structures.ASSETS.parent / relative).read_bytes()
        native_base = (structures.ASSETS.parent / native_relative).read_bytes()
        old = b'"minecraft:spawners/trial_chamber/items_to_drop_when_ominous"'
        new = b'"minecraft:spawners/trial_chamber/fixture_only_ominous"'
        self.assertIn(old, native_base)
        native_raw = native_base.replace(old, new, 1)
        fake = self.root / "engine"
        assets = fake / "assets"
        assets.mkdir(parents=True)
        registry = fake / relative
        registry.parent.mkdir(parents=True)
        registry.write_bytes(generated)
        native = fake / native_relative
        native.parent.mkdir(parents=True)
        native.write_bytes(native_raw)

        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:trial_spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, string("ominous_config", "minecraft:trial_chamber/breeze/normal"))])
        override = "minecraft/loot_table/spawners/trial_chamber/fixture_only_ominous.json"
        path = self.root / "named-trial-default-loot.jar"
        with zipfile.ZipFile(path, "w") as archive:
            for name, value in rows.items():
                archive.writestr("data/demo/" + name, value if isinstance(value, bytes) else json.dumps(value))
            archive.writestr("data/" + override, '{"type":"minecraft:chest","pools":[]}')
        release = Release(path, normalize=False)
        with patch.object(structures, "ASSETS", assets):
            report, files = structures.inspect(release)
            root, = report["sets"]
            self.assertNotIn("review", root)
            self.assertIn(override, root["resources"])
            self.assertEqual(report["engine_resources"][structures.NATIVE_TRIAL_DEFAULT_LOOT],
                             hashlib.sha256(native_raw).hexdigest())
            output = self.root / "named-trial-default-loot.zip"
            native.write_bytes(native_raw + b"\n")
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(output, release, report, files)
            self.assertFalse(output.exists())
            native.write_bytes(native_raw)
            structures.stage(output, release, report, files)
            self.assertTrue(output.is_file())

    def test_named_trial_registry_refuses_unparsed_const_loot_lookup_expression(self):
        relative = Path("crates/pumpkin-data/src/generated/trial_spawner.rs")
        raw = (structures.ASSETS.parent / relative).read_bytes()
        fake = self.root / "engine"
        assets = fake / "assets"
        assets.mkdir(parents=True)
        registry = fake / relative
        registry.parent.mkdir(parents=True)
        before = b'equipment_loot_table: Some("minecraft:equipment/trial_chamber_melee"),'
        after = b'equipment_loot_table: Some(concat!("minecraft:equipment/", "trial_chamber_melee")),'
        self.assertIn(before, raw)
        registry.write_bytes(raw.replace(before, after, 1))
        with patch.object(structures, "ASSETS", assets):
            with self.assertRaisesRegex(ValueError, "invalid pinned engine trial spawner loot fields"):
                structures.native_trial_registry()

    def test_jigsaw_final_state_tracks_actual_palette_blocks_and_preserves_bytes(self):
        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:chest"],
            ["minecraft:jigsaw", "minecraft:jigsaw", "minecraft:chest"],
        ]
        fields = [
            (0, string("pool", "demo:inn") + string("final_state", "minecraft:air")),
            (1, string("final_state", "minecraft:stone_brick_stairs[facing=west, half=top]")),
            (0, string("final_state", "minecraft:structure_void")),
            (0, string("final_state", "demo:registered_block[mode=active]")),
            (0, string("final_state", "stone[]")),
            (0, string("final_state", "minecraft:oak_fence[north=true,south=false]")),
            (2, string("final_state", "bad][") * 2),
            (0, compound_field("custom_data", string("final_state", "ignored]["))),
            (0, None),
        ]
        expected = {"minecraft:air", "minecraft:stone_brick_stairs", "minecraft:structure_void",
                    "demo:registered_block", "stone", "minecraft:oak_fence"}
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                release = self.jar(f"jigsaw-final-state-{palette_last}.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                observed = set(report["templates"]["demo/structure/square.nbt"]["block"])
                self.assertTrue(expected <= observed)
                self.assertNotIn("bad][", observed)
                output = self.root / f"jigsaw-final-state-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

    def test_jigsaw_final_state_malformed_bracket_or_lossy_fields_require_review(self):
        state = string("final_state", "minecraft:stone")
        values = [
            "", "minecraft:stone][facing=up", "minecraft:stone[facing=up",
            "minecraft:stone[facing=up]trailing", "minecraft:stone[facing=up][axis=y]",
            "minecraft:stone[facing=up,facing=west]", "minecraft:stone[facing=up=west]",
            "minecraft:stone[facing]", "minecraft:stone[facing=]", "minecraft:stone[,]",
            "minecraft:stone[facing=up,]", "minecraft:stone[=up]",
            "minecraft:stone[a=\x01b]", "minecraft::stone", "minecraft:stone{bad}",
        ]
        invalid = [string("final_state", value) for value in values]
        invalid += [state * 2, b"\x03" + name("final_state") + struct.pack(">i", 4)]
        rows = data()
        for index, fields in enumerate(invalid):
            member = f"final_state_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:jigsaw"]], [(0, fields)], palette_last=True, nbt_first=True)
        release = self.jar("jigsaw-final-state-review.jar", rows)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/final_state_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(invalid))
        for index in range(len(invalid)):
            with self.subTest(index=index):
                member = f"final_state_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                self.assertIn("malformed or duplicate jigsaw final_state",
                              root["review"][f"demo/structure/{member}.nbt"])
        output = self.root / "jigsaw-final-state-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_connector_labels_and_deferred_unrelated_state_storage_keep_scope(self):
        rows = data()
        long_labels = (string("name", "a" * 300) + string("target", "demo:" + "b" * 600)
                       + string("joint", "aligned"))
        # Ordinary UTF-8 supplementary characters are unrelated block data,
        # not a Java modified-UTF decoding requirement for connector labels.
        unrelated_utf8 = b"\x08" + name("name") + struct.pack(">H", 4) + b"\xf0\x9f\x98\x80"
        bad_label = string("name", "INVALID")
        large_states = 8193  # beyond the Java reader's 8,192 reference limit
        for index, (palette, fields) in enumerate((
                (["minecraft:jigsaw"], [(0, long_labels)]),
                (["minecraft:stone"], [(0, unrelated_utf8)]),
                (["minecraft:stone"] * large_states, [(i, bad_label) for i in range(large_states)]))):
            for palette_last in (False, True):
                with self.subTest(index=index, palette_last=palette_last):
                    raw = template_block_data([palette], fields, palette_last=palette_last, nbt_first=True)
                    rows["structures/square.nbt"] = raw
                    release = self.jar(f"connector-scope-{index}-{palette_last}.jar", rows)
                    report, files = structures.inspect(release)
                    self.assertNotIn("review", report["sets"][0])
                    output = self.root / f"connector-scope-{index}-{palette_last}.zip"
                    structures.stage(output, release, report, files)
                    with zipfile.ZipFile(output) as archive:
                        self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

        # The large deferred mask must still reject a later actual alternate
        # Jigsaw state; malformed raw UTF-8 is never accepted as its label.
        large = ["minecraft:stone"] * large_states
        cases = (
            ([large, large[:-1] + ["minecraft:jigsaw"]],
             [(i, bad_label) for i in range(large_states)], "malformed or duplicate jigsaw connector metadata"),
            ([["minecraft:jigsaw"]], [(0, unrelated_utf8)], "malformed or duplicate jigsaw connector metadata"),
            ([["minecraft:stone"]], [((1 << 31) - 1, bad_label)], "invalid or oversized structure NBT"),
        )
        for index, (palettes, fields, reason) in enumerate(cases):
            with self.subTest(index=index):
                rows["structures/square.nbt"] = template_block_data(
                    palettes, fields, palette_last=True, nbt_first=True)
                release = self.jar(f"connector-scope-blocked-{index}.jar", rows)
                report, files = structures.inspect(release)
                self.assertIn(reason, report["sets"][0]["review"]["demo/structure/square.nbt"])
                output = self.root / f"connector-scope-blocked-{index}.zip"
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    structures.stage(output, release, report, files)
                self.assertFalse(output.exists())

    def test_jigsaw_authored_connector_metadata_keeps_exact_priorities_and_defaults(self):
        def integer(field, value):
            return b"\x03" + name(field) + struct.pack(">i", value)

        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:chest"],
            ["minecraft:jigsaw", "minecraft:jigsaw", "minecraft:chest"],
        ]
        fields = [
            (0, string("pool", "demo:inn") + string("name", "demo:connector")
                + string("target", "demo:next") + string("joint", "aligned")
                + integer("selection_priority", (1 << 31) - 1)
                + integer("placement_priority", -(1 << 31))),
            (1, string("name", "bare") + string("target", "bare")
                + string("joint", "rollable") + integer("selection_priority", 0)
                + integer("placement_priority", 4)),
            (0, string("name", "") + string("target", "")),
            (0, None),
            (2, string("name", "Invalid text") * 2 + string("joint", "foreign")
                + b"\x04" + name("placement_priority") + struct.pack(">q", 5)),
            (0, compound_field("nested", string("joint", "ignored nested")
                               + string("name", "ignored nested"))),
        ]
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                release = self.jar(f"jigsaw-connector-metadata-{palette_last}.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                output = self.root / f"jigsaw-connector-metadata-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

    def test_jigsaw_malformed_direct_connectors_require_selected_template_review(self):
        def integer(field, value):
            return b"\x03" + name(field) + struct.pack(">i", value)

        invalid = [
            string("name", "demo:a") * 2,
            string("target", "demo:b") * 2,
            string("name", "invalid name"),
            string("target", "demo::bad"),
            integer("name", 1),
            integer("target", 2),
            string("joint", "ALIGNED"),
            string("joint", ""),
            string("joint", "rollable") * 2,
            integer("joint", 0),
            b"\x01" + name("selection_priority") + b"\x05",
            b"\x02" + name("placement_priority") + struct.pack(">h", 5),
            b"\x04" + name("placement_priority") + struct.pack(">q", 5),
            string("selection_priority", "3"),
            integer("selection_priority", 2) * 2,
            integer("placement_priority", -2) * 2,
        ]
        rows = data()
        for index, fields in enumerate(invalid):
            member = f"connector_metadata_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:jigsaw"]], [(0, fields)], palette_last=True, nbt_first=True)
        release = self.jar("jigsaw-connector-review.jar", rows)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/connector_metadata_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(invalid))
        for index in range(len(invalid)):
            with self.subTest(index=index):
                member = f"connector_metadata_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                self.assertIn("malformed or duplicate jigsaw connector metadata",
                              root["review"][f"demo/structure/{member}.nbt"])
        output = self.root / "jigsaw-connector-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_authored_hive_occupant_death_loot_tracks_only_actual_hive_shapes(self):
        def seed(value):
            return b"\x04" + name("DeathLootTableSeed") + struct.pack(">q", value)

        def bee(field, table, entity=None, extra=b""):
            payload = string("DeathLootTable", table) + extra
            if entity is not None:
                payload += string("id", entity)
            return compound_field(field, payload)

        # Raw palette fallback (including an alternate palette), and explicit
        # block entity identity independent of the raw block. Non-hive data
        # and unrelated nested lookalikes are not interpreted as occupants.
        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:beehive", "minecraft:stone"],
            ["minecraft:jigsaw", "bee_nest", "beehive", "minecraft:stone"],
        ]
        fields = [
            (0, string("pool", "demo:inn")),
            (1, compounds("bees",
                          bee("entity_data", "demo:death/modern", "minecraft:bee",
                              seed(-(1 << 63))
                              + compound_field("custom_data", string("DeathLootTable", "demo:ignored_nested"))),
                          bee("entity_data", "demo:death/default_id", extra=seed(0)))),
            (2, compounds("Bees", bee("EntityData", "demo:death/legacy", "bee",
                                      seed((1 << 63) - 1)))),
            (3, compounds("bees", bee("entity_data", "demo:death/explicit"))
                + string("id", "minecraft:beehive")),
            (2, compounds("bees", compound_field("entity_data", string("id", "demo:invalid")))
                + string("id", "minecraft:barrel")),
            (3, string("bees", "unrelated block payload")),
            (2, compounds("bees")),
            (2, compounds("bees", compound_field("entity_data", seed(14)))),
        ]
        wanted = sorted("demo:death/" + key for key in ("modern", "default_id", "legacy", "explicit"))
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                for key in wanted:
                    rows["loot_tables/" + key.split(":", 1)[1] + ".json"] = dict(
                        type="minecraft:entity", pools=[])
                release = self.jar(f"authored-hive-{palette_last}.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                self.assertEqual(report["templates"]["demo/structure/square.nbt"]["loot"], wanted)
                output = self.root / f"authored-hive-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)
                    for key in wanted:
                        path = "demo/loot_table/" + key.split(":", 1)[1] + ".json"
                        self.assertIn(path, root["resources"])
                        self.assertEqual(archive.read("data/" + path), files[path])

    def test_authored_hive_invalid_or_missing_loot_requires_selected_root_review(self):
        def hive(payload):
            return compounds("bees", compound_field("entity_data", payload))

        loot = string("DeathLootTable", "demo:chests/inn")
        long_seed = b"\x04" + name("DeathLootTableSeed") + struct.pack(">q", 5)
        int_seed = b"\x03" + name("DeathLootTableSeed") + struct.pack(">i", 5)
        invalid = [
            string("bees", "not a list"),
            coordinate_list("bees", 3, "i", (1,)),
            compounds("bees", b""),
            compounds("bees", string("entity_data", "not a compound")),
            compounds("bees", compound_field("entity_data", loot) + compound_field("EntityData", loot)),
            compounds("bees") + compounds("Bees"),
            compounds("bees") * 2,
            hive(string("id", "minecraft:zombie")),
            hive(string("id", "bee") * 2),
            hive(loot * 2),
            hive(string("DeathLootTable", "")),
            hive(b"\x03" + name("DeathLootTable") + struct.pack(">i", 1)),
            hive(int_seed),
            hive(long_seed * 2),
        ]
        cases = [(fields, "malformed or ambiguous authored hive occupant loot", None)
                 for fields in invalid]
        cases += [(hive(string("DeathLootTable", "demo:missing_bee_death")),
                   "missing definition", "demo/loot_table/missing_bee_death.json")]
        rows = data()
        for index, (fields, _, _) in enumerate(cases):
            member = f"hive_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:bee_nest"]], [(0, fields)], palette_last=True, nbt_first=True)
        release = self.jar("hive-loot-review.jar", rows)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/hive_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(cases))
        for index, (_, reason, target) in enumerate(cases):
            with self.subTest(index=index):
                member = f"hive_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                path = target or f"demo/structure/{member}.nbt"
                self.assertIn(reason, root["review"][path])
        output = self.root / "hive-loot-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_ordinary_spawner_simple_identity_forms_bind_pinned_registry_and_stage(self):
        def nested(entity, extra=b""):
            return compound_field("entity", string("id", entity) + extra)

        def data_target(entity):
            return compound_field("SpawnData", nested(entity))

        def potential(entity, modern=True):
            body = nested(entity)
            if modern:
                body = compound_field("data", body)
            return body + b"\x03" + name("weight") + struct.pack(">i", 2)

        palettes = [
            ["minecraft:jigsaw", "minecraft:stone", "minecraft:spawner", "minecraft:stone"],
            ["minecraft:jigsaw", "spawner", "minecraft:spawner", "minecraft:stone"],
        ]
        fields = [
            (0, string("pool", "demo:inn")),
            (1, data_target("minecraft:zombie")
                + b"\x03" + name("Delay") + struct.pack(">i", -1)
                + b"\x02" + name("MinSpawnDelay") + struct.pack(">h", 200)
                + b"\x03" + name("MaxSpawnDelay") + struct.pack(">i", 32767)
                + b"\x01" + name("SpawnCount") + b"\x04"),
            (2, compound_field("SpawnData", string("id", "skeleton"))),
            (2, compounds("SpawnPotentials", potential("minecraft:spider"))),
            (2, compounds("SpawnPotentials", potential("minecraft:cave_spider", modern=False))),
            (2, string("EntityId", "husk")),
            (2, data_target("minecraft:zombie") + compounds("SpawnPotentials", potential("zombie"))),
            (3, compound_field("SpawnData", nested("minecraft:ravager",
                    string("pumpkin:custom_spawn_kind", "demo:guard")))
                + string("id", "minecraft:mob_spawner")),
            (2, compounds("SpawnPotentials")),
            (2, compounds("SpawnPotentials", potential("demo:unknown"), potential("demo:other"))
                + string("id", "minecraft:barrel")),
            (3, string("SpawnData", "unrelated invalid payload")),
        ]
        expected = sorted("minecraft:" + kind for kind in (
            "zombie", "skeleton", "spider", "cave_spider", "husk", "ravager"))
        registry_hash = hashlib.sha256((structures.ASSETS / "entities.json").read_bytes()).hexdigest()
        for palette_last in (False, True):
            with self.subTest(palette_last=palette_last):
                rows = data()
                raw = template_block_data(palettes, fields,
                                          palette_last=palette_last, nbt_first=palette_last)
                rows["structures/square.nbt"] = raw
                release = self.jar("simple-spawners.jar", rows)
                report, files = structures.inspect(release)
                root, = report["sets"]
                self.assertNotIn("review", root)
                metadata = report["templates"]["demo/structure/square.nbt"]
                self.assertEqual(metadata["spawner_entity"], expected)
                self.assertEqual(metadata["spawner_kind"], ["demo:guard"])
                self.assertIn(structures.NATIVE_ENTITY_REGISTRY, root["engine"])
                self.assertEqual(report["engine_resources"][structures.NATIVE_ENTITY_REGISTRY],
                                 registry_hash)
                output = self.root / f"simple-spawners-{palette_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

    def test_ordinary_spawner_lossy_shapes_and_unknown_physical_ids_require_review(self):
        def nested(entity, extra=b""):
            return compound_field("entity", string("id", entity) + extra)

        def target(entity, extra=b""):
            return compound_field("SpawnData", nested(entity) + extra)

        def potential(entity, extra=b""):
            return compound_field("data", nested(entity, extra))

        invalid = [
            compounds("SpawnPotentials", potential("minecraft:zombie"), potential("minecraft:skeleton")),
            target("minecraft:zombie") + compounds("SpawnPotentials", potential("minecraft:skeleton")),
            compound_field("SpawnData", nested("minecraft:zombie",
                           b"\x05" + name("Health") + struct.pack(">f", 5.0))),
            target("minecraft:zombie", compound_field("equipment", string("loot_table", "demo:kit"))),
            target("minecraft:zombie", compound_field("custom_spawn_rules", b"")),
            compounds("SpawnPotentials", potential("minecraft:zombie",
                       string("pumpkin:custom_spawn_kind", "demo:guard"))),
            target("minecraft:zombie") * 2,
            compound_field("SpawnData", nested("minecraft:zombie") + string("id", "minecraft:skeleton")),
            string("SpawnData", "wrong tag"),
            compounds("SpawnPotentials", potential("minecraft:zombie") + string("weight", "wrong")),
            compound_field("SpawnData", nested("minecraft:zombie") + nested("minecraft:zombie")),
            b"\x03" + name("MaxSpawnDelay") + struct.pack(">i", 32768),
            b"\x03" + name("Delay") + struct.pack(">i", -32769),
            b"\x04" + name("SpawnRange") + struct.pack(">q", 4),
            (b"\x02" + name("SpawnCount") + struct.pack(">h", 4)) * 2,
        ]
        # The native reader frames many NBT members in one bounded batch.
        # Keep each failing structure root independent while avoiding a new
        # helper JVM for every tiny malformed fixture.
        cases = [(fields, "ordinary spawner has unsupported or ambiguous authored spawn data")
                 for fields in invalid]
        cases += [(target(unknown), "ordinary spawner physical entity not in pinned engine registry")
                  for unknown in ("demo:dragon", "minecraft:invented_entity")]
        rows = data()
        for index, (fields, _) in enumerate(cases):
            member = f"spawner_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = template_block_data(
                [["minecraft:spawner"]], [(0, fields)], palette_last=True, nbt_first=True)
        release = self.jar("ordinary-spawner-review-cases.jar", rows)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/spawner_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(cases))
        for index, (_, reason) in enumerate(cases):
            with self.subTest(index=index):
                member = f"spawner_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                self.assertIn(reason, root["review"][f"demo/structure/{member}.nbt"])
        output = self.root / "ordinary-spawner-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_ordinary_spawner_engine_registry_receipt_cannot_drift_before_stage(self):
        raw_registry = (structures.ASSETS / "entities.json").read_bytes()
        registry = self.root / "engine-assets/entities.json"
        registry.parent.mkdir()
        registry.write_bytes(raw_registry)
        rows = data()
        rows["structures/square.nbt"] = template_block_data(
            [["minecraft:jigsaw", "minecraft:spawner"]],
            [(0, string("pool", "demo:inn")),
             (1, compound_field("SpawnData", compound_field("entity", string("id", "minecraft:zombie"))))])
        release = self.jar("spawner-registry-receipt.jar", rows)
        with patch.object(structures, "ASSETS", self.root / "missing-assets"):
            missing, _ = structures.inspect(release)
            root, = missing["sets"]
            self.assertIn("unavailable pinned engine entity registry",
                          root["review"]["demo/structure/square.nbt"])
            unrelated, _ = structures.inspect(self.jar("unrelated-registry.jar", data()))
            ordinary_root, = unrelated["sets"]
            self.assertNotIn("review", ordinary_root)
            self.assertNotIn(structures.NATIVE_ENTITY_REGISTRY, ordinary_root["engine"])
        with patch.object(structures, "ASSETS", registry.parent):
            report, files = structures.inspect(release)
            root, = report["sets"]
            self.assertNotIn("review", root)
            registry.write_bytes(raw_registry + b"\n")
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                list(structures.templates(release, report))
            output = self.root / "spawner-registry-receipt.zip"
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(output, release, report, files)
            self.assertFalse(output.exists())
            registry.write_bytes(raw_registry)
            structures.stage(output, release, report, files)
            self.assertTrue(output.is_file())

    def test_entity_death_loot_and_native_long_seed_sites_retain_selected_bytes(self):
        def seed(field, value):
            return b"\x04" + name(field) + struct.pack(">q", value)

        def entity(fields):
            return (coordinate_list("pos", 6, "d", (0.5, 0.0, 0.5))
                    + coordinate_list("blockPos", 3, "i", (0, 0, 0))
                    + compound_field("nbt", fields))

        rows = data()
        square = template_entity_vectors(3, "i", [
            entity(seed("DeathLootTableSeed", -(1 << 63))
                   + string("DeathLootTable", "demo:death/zombie")
                   + string("id", "minecraft:zombie")
                   + compound_field("custom_data", string("DeathLootTable", "demo:ignored_nested"))),
            entity(string("id", "minecraft:skeleton")
                   + string("DeathLootTable", "demo:death/skeleton")
                   + seed("DeathLootTableSeed", (1 << 63) - 1)),
            entity(string("id", "minecraft:chest_minecart")
                   + seed("LootTableSeed", 51) + string("LootTable", "demo:chests/cart")),
            entity(string("id", "minecraft:husk") + seed("DeathLootTableSeed", 0)),
        ])
        inn = template_block_data([["minecraft:jigsaw", "minecraft:chest"]],
                                  [(0, string("pool", "demo:square")),
                                   (1, seed("LootTableSeed", -(1 << 63)) + string("LootTable", "demo:chests/inn")
                                       + string("DeathLootTable", "demo:ignored_block")),
                                   (1, string("LootTableSeed", "ignored without LootTable"))],
                                  palette_last=True, nbt_first=True)
        rows["structures/square.nbt"] = square
        rows["structure/inn.nbt"] = inn
        for key in ("death/zombie", "death/skeleton", "chests/cart"):
            rows[f"loot_tables/{key}.json"] = dict(
                type="minecraft:entity" if key.startswith("death/") else "minecraft:chest", pools=[])
        release = self.jar("authored-death-loot.jar", rows)
        report, files = structures.inspect(release)
        root, = report["sets"]
        self.assertNotIn("review", root)
        self.assertEqual(report["templates"]["demo/structure/square.nbt"]["loot"],
                         ["demo:chests/cart", "demo:death/skeleton", "demo:death/zombie"])
        self.assertEqual(report["templates"]["demo/structure/inn.nbt"]["loot"],
                         ["demo:chests/inn"])
        output = self.root / "authored-death-loot.zip"
        structures.stage(output, release, report, files)
        with zipfile.ZipFile(output) as archive:
            self.assertEqual(archive.read("data/demo/structure/square.nbt"), square)
            self.assertEqual(archive.read("data/demo/structure/inn.nbt"), inn)
            for key in ("death/zombie", "death/skeleton", "chests/cart", "chests/inn"):
                path = f"demo/loot_table/{key}.json"
                self.assertIn(path, root["resources"])
                self.assertEqual(archive.read("data/" + path), files[path])

    def test_death_loot_and_seed_shape_or_missing_definition_fail_selected_roots(self):
        def seed(field, value):
            return b"\x04" + name(field) + struct.pack(">q", value)

        def entity_template(fields):
            entity = (coordinate_list("pos", 6, "d", (0.5, 0.0, 0.5))
                      + coordinate_list("blockPos", 3, "i", (0, 0, 0))
                      + compound_field("nbt", string("id", "minecraft:zombie") + fields))
            return template_entity_vectors(3, "i", [entity])

        death_key = string("DeathLootTable", "demo:chests/inn")
        ordinary_key = string("LootTable", "demo:chests/inn")
        int_death_seed = b"\x03" + name("DeathLootTableSeed") + struct.pack(">i", 3)
        int_seed = b"\x03" + name("LootTableSeed") + struct.pack(">i", 3)
        invalid_death = "invalid or duplicate DeathLootTable field"
        invalid_death_seed = "invalid or duplicate DeathLootTableSeed field"
        invalid_seed = "invalid or duplicate LootTableSeed field"
        cases = [
            (entity_template(death_key * 2), invalid_death, None),
            (entity_template(string("DeathLootTable", "")), invalid_death, None),
            (entity_template(b"\x03" + name("DeathLootTable") + struct.pack(">i", 4)), invalid_death, None),
            (entity_template(death_key + int_death_seed), invalid_death_seed, None),
            (entity_template(int_death_seed), invalid_death_seed, None),
            (entity_template(seed("DeathLootTableSeed", 3) * 2), invalid_death_seed, None),
            (entity_template(ordinary_key + int_seed), invalid_seed, None),
            (entity_template(seed("LootTableSeed", 3) * 2 + ordinary_key), invalid_seed, None),
            (template_block_data([["minecraft:chest"]], [(0, int_seed + ordinary_key)]), invalid_seed, None),
            (entity_template(string("DeathLootTable", "demo:missing_death")), "missing definition",
             "demo/loot_table/missing_death.json"),
        ]
        rows = data()
        for index, (raw, _, _) in enumerate(cases):
            member = f"death_case_{index}"
            rows[f"worldgen/structure_set/{member}.json"] = dict(
                rows["worldgen/structure_set/town.json"],
                structures=[dict(weight=1, structure="demo:" + member)])
            rows[f"worldgen/structure/{member}.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="demo:" + member)
            rows[f"worldgen/template_pool/{member}.json"] = pool("demo:" + member)
            rows[f"structures/{member}.nbt"] = raw
        release = self.jar("death-loot-review.jar", rows)
        report, files = structures.inspect(
            release, patterns=("demo/worldgen/structure_set/death_case_*.json",))
        roots = {row["root"]: row for row in report["sets"]}
        self.assertEqual(len(roots), len(cases))
        for index, (_, reason, target) in enumerate(cases):
            with self.subTest(index=index):
                member = f"death_case_{index}"
                root = roots[f"demo/worldgen/structure_set/{member}.json"]
                path = target or f"demo/structure/{member}.nbt"
                self.assertIn(reason, root["review"][path])
        output = self.root / "death-loot-review.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(output, release, report, files)
        self.assertFalse(output.exists())

    def test_template_block_geometry_is_bounded_by_declared_size_in_either_field_order(self):
        for size_last in (False, True):
            with self.subTest(size_last=size_last):
                rows = data()
                raw = template_geometry((2, 3, 4), [(0, 0, 0), (1, 2, 3)], size_last=size_last)
                rows["structures/square.nbt"] = raw
                release = self.jar("geometry.jar", rows)
                report, files = structures.inspect(release)
                row, = report["sets"]
                self.assertNotIn("review", row)
                output = self.root / f"geometry-{size_last}.zip"
                structures.stage(output, release, report, files)
                with zipfile.ZipFile(output) as archive:
                    self.assertEqual(archive.read("data/demo/structure/square.nbt"), raw)

        positions = [(-1, 0, 0), (0, -1, 0), (0, 0, -1), (2, 0, 0), (0, 3, 0), (0, 0, 4)]
        for pos in positions:
            for size_last in (False, True):
                with self.subTest(pos=pos, size_last=size_last):
                    rows = data()
                    rows["structures/square.nbt"] = template_geometry(
                        (2, 3, 4), [(0, 0, 0), pos], size_last=size_last)
                    release = self.jar("bad-geometry.jar", rows)
                    report, files = structures.inspect(release)
                    row, = report["sets"]
                    self.assertIn("block position outside declared template size",
                                  row["review"]["demo/structure/square.nbt"])
                    with self.assertRaisesRegex(ValueError, "unresolved"):
                        structures.stage(self.root / "bad-geometry.zip", release, report, files)

    def test_jigsaw_pool_retains_existing_per_element_weight_rules(self):
        self.assertEqual(list(structures.weighted([dict(element="x", weight=150)], "element")), ["x"])
        self.assertEqual(list(structures.weighted([dict(element="x")], "element")), ["x"])
        with self.assertRaisesRegex(ValueError, "invalid weight"):
            list(structures.weighted([dict(element="x", weight=151)], "element"))

    def test_optional_biome_members_trace_present_entries_and_ignore_absent_ones(self):
        rows = data()
        extra = "demo/tags/worldgen/biome/extra.json"
        rows["tags/worldgen/biome/extra.json"] = dict(values=["minecraft:plains"])
        rows["tags/worldgen/biome/temperate.json"]["values"] += [
            dict(id="#demo:extra", required=False),
            dict(id="minecraft:desert", required=False),
            dict(id="minecraft:unknown", required=False),
            dict(id="#demo:missing", required=False),
            dict(id="demo:not_installed", required=False),
        ]
        desert = self.root / "minecraft/worldgen/biome/desert.json"
        desert.write_bytes(b"{}")
        release = self.jar("optional.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertNotIn("review", row)
        self.assertIn(extra, row["resources"])
        self.assertIn(extra, files)
        self.assertEqual(row["engine"], ["minecraft/worldgen/biome/desert.json",
                                         "minecraft/worldgen/biome/plains.json"])
        self.assertFalse(any("missing" in path or "not_installed" in path for path in row["resources"]))
        staged = self.root / "optional.zip"
        structures.stage(staged, release, report, files)
        with zipfile.ZipFile(staged) as archive:
            self.assertIn("data/" + extra, archive.namelist())

    def test_present_optional_custom_biome_and_malformed_tag_require_review(self):
        rows = data()
        rows["tags/worldgen/biome/temperate.json"]["values"] += [
            dict(id="demo:custom", required=False),
            dict(id="#demo:broken", required=False),
        ]
        rows["worldgen/biome/custom.json"] = {}
        rows["tags/worldgen/biome/broken.json"] = b"{"
        release = self.jar("optional-bad.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("review worldgen/biome definition", row["review"]["demo/worldgen/biome/custom.json"])
        self.assertIn("demo/tags/worldgen/biome/broken.json", row["review"])
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(self.root / "blocked-optional.zip", release, report, files)

    def test_missing_port_override_does_not_select_builtin_in_its_place(self):
        rows = data()
        override = "minecraft/tags/worldgen/biome/extra.json"
        rows["tags/worldgen/biome/temperate.json"]["values"].append(
            dict(id="#minecraft:extra", required=False))
        engine = self.root / override
        engine.parent.mkdir(parents=True)
        engine.write_bytes(b'{"values":[]}')
        path = self.root / "optional-override.jar"
        with zipfile.ZipFile(path, "w") as archive:
            for member, value in rows.items():
                archive.writestr("data/demo/" + member, value if isinstance(value, bytes) else json.dumps(value))
            archive.writestr("data/" + override, '{"values":["minecraft:plains"]}')
        release = Release(path, normalize=False)
        port = self.root / "port"
        for member, (_, raw) in release.data.items():
            if member == override:
                continue
            dest = port / "resources/data" / member
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(raw)
        report, _ = structures.inspect(release, port=port)
        row, = report["sets"]
        self.assertEqual(row["review"][override], "missing definition")
        self.assertNotIn(override, row["engine"])
        dest = port / "resources/data" / override
        dest.parent.mkdir(parents=True)
        dest.write_bytes(release.data[override][1])
        repaired, _ = structures.inspect(release, port=port)
        row, = repaired["sets"]
        self.assertNotIn("review", row)
        self.assertIn(override, row["resources"])
        self.assertNotIn(override, row["engine"])

    def test_generated_static_loot_bundle_membership_and_receipts(self):
        relative = Path("crates/pumpkin-data/src/generated")
        loader_raw = (structures.ASSETS.parent / relative / "loot_table.rs").read_bytes()
        fallback_relative = Path("crates/pumpkin-core/src/data/datapack/loot_modifier_loader.rs")
        fallback_raw = (structures.ASSETS.parent / fallback_relative).read_bytes()
        fake = self.root / "engine"
        assets = fake / "assets"
        assets.mkdir(parents=True)
        vanilla = assets / "datapack/data"
        plains = vanilla / "minecraft/worldgen/biome/plains.json"
        plains.parent.mkdir(parents=True)
        plains.write_text("{}", encoding="utf-8")
        generated = fake / relative
        generated.mkdir(parents=True)
        loader, bundle = generated / "loot_table.rs", generated / "loot_table_bundle.bin.gz"
        loader.write_bytes(loader_raw)
        fallback = fake / fallback_relative
        fallback.parent.mkdir(parents=True)
        fallback.write_bytes(fallback_raw)

        def archive(rows):
            framed = bytearray(struct.pack("<I", len(rows)))
            for name, value in rows:
                key_bytes = name.encode("utf-8")
                json_bytes = value if isinstance(value, bytes) else json.dumps(value).encode("utf-8")
                framed.extend(struct.pack("<HI", len(key_bytes), len(json_bytes)))
                framed.extend(key_bytes)
                framed.extend(json_bytes)
            return gzip.compress(framed, mtime=0)

        base_entries = [
            ("chests/alpha", dict(type="minecraft:chest", pools=[])),
            ("chests/beta", dict(type="minecraft:chest", pools=[])),
        ]
        original_bundle = archive(base_entries)
        bundle.write_bytes(original_bundle)
        rows = data()
        rows["structure/inn.nbt"] = template("demo:square", "minecraft:chests/alpha")
        rows["worldgen/processor_list/processors.json"]["processors"] = [
            dict(processor_type="minecraft:rule", rules=[
                dict(input_predicate=dict(predicate_type="minecraft:always_true"),
                     output_state="minecraft:chest",
                     block_entity_modifier=dict(type="minecraft:append_loot", loot_table="demo:extra"))])]
        rows["loot_table/extra.json"] = dict(pools=[dict(
            entries=[dict(type="minecraft:loot_table", value="minecraft:chests/beta")],
            conditions=[dict(condition="minecraft:reference", name="minecraft:tool/can_shear")])])
        release = self.jar("generated-loot.jar", rows)
        alpha = "minecraft/loot_table/chests/alpha.json"
        beta = "minecraft/loot_table/chests/beta.json"
        predicate = "minecraft/predicate/tool/can_shear.json"
        with (patch.object(structures, "ASSETS", assets),
              patch.object(structures, "VANILLA", vanilla)):
            names, keys, bundle_digest, source_digest = structures.native_loot_registry()
            self.assertEqual(names, {"minecraft:chests/alpha", "minecraft:chests/beta"})
            self.assertIn("minecraft:tool/can_shear", keys)
            self.assertNotIn("minecraft:fixture/missing", keys)
            with self.assertRaisesRegex(ValueError, "unavailable engine resource"):
                structures.engine_loot_digest("minecraft/loot_table/chests/missing.json",
                                              (names, keys, bundle_digest, source_digest))
            with self.assertRaisesRegex(ValueError, "unavailable engine resource"):
                structures.engine_loot_digest("minecraft/predicate/tool/missing.json",
                                              (names, keys, bundle_digest, source_digest))
            provenance = hashlib.sha256(loader_raw).digest() + hashlib.sha256(fallback_raw).digest()
            self.assertEqual(source_digest, hashlib.sha256(provenance).hexdigest())
            self.assertEqual(bundle_digest, hashlib.sha256(provenance + original_bundle).hexdigest())
            report, files = structures.inspect(release)
            row, = report["sets"]
            self.assertNotIn("review", row)
            self.assertTrue({alpha, beta, predicate}.issubset(row["engine"]))
            self.assertEqual(report["engine_resources"][alpha], bundle_digest)
            self.assertEqual(report["engine_resources"][beta], bundle_digest)
            self.assertEqual(report["engine_resources"][predicate], source_digest)
            output = self.root / "generated-loot.zip"
            structures.stage(output, release, report, files)
            with zipfile.ZipFile(output) as archive_file:
                self.assertTrue(all("data/" + path not in archive_file.namelist()
                                    for path in (alpha, beta, predicate)))

            # A complete valid changed archive still invalidates the exact
            # old receipt. Extra members, trailing/concatenated streams,
            # aliases, duplicate/unsorted keys and malformed payloads fail
            # the bounded generated membership proof itself.
            bundle.write_bytes(archive(base_entries + [("chests/gamma", dict(pools=[]))]))
            changed = self.root / "generated-loot-drift.zip"
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(changed, release, report, files)
            self.assertFalse(changed.exists())
            for malformed in (
                    original_bundle + original_bundle, original_bundle + b"tail",
                    original_bundle[:-1], archive([]), archive(list(reversed(base_entries))),
                    archive(base_entries + [base_entries[-1]]),
                    archive([("minecraft:chests/alpha", dict(pools=[]))]),
                    archive([("chests/alpha", b"not json")]),
                    archive([("chests/alpha", b"\xef\xbb\xbf{}")])):
                bundle.write_bytes(malformed)
                with self.assertRaises(ValueError):
                    structures.native_loot_registry()
            bundle.write_bytes(original_bundle)
            loader.write_bytes(loader_raw.replace(b"entry_key.cmp(key)", b"entry_key.cmp(\"unknown\")", 1))
            with self.assertRaisesRegex(ValueError, "invalid pinned engine static loot registry"):
                structures.native_loot_registry()
            loader.write_bytes(loader_raw.replace(
                b"Some(Arc::clone(guard.entry(index).or_insert(parsed)))", b"None", 1))
            with self.assertRaisesRegex(ValueError, "invalid pinned engine static loot registry"):
                structures.native_loot_registry()
            loader.write_bytes(loader_raw)
            # The loader receipt also binds LF vs CRLF bytes, while the
            # actual syntax remains readable under either checkout.
            loader.write_bytes(other_newlines(loader_raw))
            fallback.write_bytes(other_newlines(fallback_raw))
            alternate = structures.native_loot_registry()
            self.assertEqual(alternate[:2], (names, keys))
            self.assertNotEqual(alternate[2:], (bundle_digest, source_digest))
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(changed, release, report, files)
            self.assertFalse(changed.exists())
            loader.write_bytes(loader_raw)
            fallback.write_bytes(fallback_raw)
            self.assertIn(b"pumpkin_data::loot_table::get_loot_table(key)", fallback_raw)
            fallback.write_bytes(fallback_raw.replace(
                b"pumpkin_data::loot_table::get_loot_table(key)",
                b'pumpkin_data::loot_table::get_loot_table("wrong")', 1))
            with self.assertRaisesRegex(ValueError, "invalid pinned engine static loot fallback path"):
                structures.native_loot_registry()
            fallback.write_bytes(fallback_raw)

            # Source overrides must win. A malformed present override still
            # requires review, rather than falling back to compiled loot.
            override_path = self.root / "generated-loot-override.jar"
            override = json.dumps(dict(pools=[])).encode()
            for raw, valid in ((override, True), (b"not valid JSON", False)):
                with zipfile.ZipFile(override_path, "w") as archive_file:
                    for path, value in rows.items():
                        archive_file.writestr("data/demo/" + path, value if isinstance(value, bytes) else json.dumps(value))
                    archive_file.writestr("data/" + alpha, raw)
                replacement = Release(override_path, normalize=False)
                replaced, files = structures.inspect(replacement)
                row, = replaced["sets"]
                self.assertNotIn(alpha, row["engine"])
                if valid:
                    self.assertNotIn("review", row)
                    self.assertIn(alpha, row["resources"])
                    output = self.root / "generated-loot-dynamic.zip"
                    structures.stage(output, replacement, replaced, files)
                    with zipfile.ZipFile(output) as archive_file:
                        self.assertEqual(archive_file.read("data/" + alpha), raw)
                else:
                    self.assertIn(alpha, row["review"])

            # Required unknown names remain unresolved rather than being
            # certified merely because some bundled table or predicate exists.
            missing = data()
            missing["structure/inn.nbt"] = template("demo:square", "minecraft:chests/missing")
            found, _ = structures.inspect(self.jar("generated-loot-missing.jar", missing))
            self.assertIn("unavailable engine resource minecraft/loot_table/chests/missing.json",
                          str(found["sets"][0]["review"]))
            missing["structure/inn.nbt"] = template("demo:square", "demo:chests/inn")
            missing["loot_tables/chests/inn.json"]["pools"] = [
                dict(entries=[], conditions=[dict(condition="minecraft:reference",
                                                  name="minecraft:tool/missing")])]
            found, _ = structures.inspect(self.jar("generated-predicate-missing.jar", missing))
            self.assertIn("unavailable engine resource minecraft/predicate/tool/missing.json",
                          str(found["sets"][0]["review"]))

    def test_pinned_static_loot_lookup_contains_expected_native_keys(self):
        # Ordinary checked-out engine input: assert the real bundled format
        # can be consumed without printing or exporting any bundle contents.
        names, predicates, bundle_digest, source_digest = structures.native_loot_registry()
        self.assertIn("minecraft:chests/ruined_portal", names)
        self.assertIn("minecraft:tool/can_shear", predicates)
        self.assertRegex(bundle_digest, r"^[0-9a-f]{64}$")
        self.assertRegex(source_digest, r"^[0-9a-f]{64}$")


    def test_generated_static_processor_lookup_and_stage_receipt(self):
        relative = Path("crates/pumpkin-data/src/generated/processor_list.rs")
        loader_relative = Path("crates/pumpkin-world/src/generation/structure/template/processor.rs")
        generated_raw = (structures.ASSETS.parent / relative).read_bytes()
        loader_raw = (structures.ASSETS.parent / loader_relative).read_bytes()
        # Assert the ordinary pinned generated lookup is recognized before
        # deriving synthetic source-negative controls.
        actual, digest = structures.native_processor_registry()
        self.assertIn("minecraft:mossify_10_percent", actual)
        self.assertIn("minecraft:trail_ruins_houses_archaeology", actual)
        self.assertRegex(digest, r"^[0-9a-f]{64}$")

        fake = self.root / "processor-engine"
        assets = fake / "assets"
        vanilla = assets / "datapack/data"
        plains = vanilla / "minecraft/worldgen/biome/plains.json"
        plains.parent.mkdir(parents=True)
        plains.write_text("{}", encoding="utf-8")
        generated, loader = fake / relative, fake / loader_relative
        generated.parent.mkdir(parents=True)
        loader.parent.mkdir(parents=True)
        generated.write_bytes(generated_raw)
        loader.write_bytes(loader_raw)
        rows = data()
        for name in ("square", "inn"):
            rows[f"worldgen/template_pool/{name}.json"]["elements"][0]["element"]["processors"] = (
                "minecraft:mossify_10_percent")
        path = "minecraft/worldgen/processor_list/mossify_10_percent.json"
        release = self.jar("compiled-processor.jar", rows)

        with (patch.object(structures, "ASSETS", assets),
              patch.object(structures, "VANILLA", vanilla)):
            found, files = structures.inspect(release)
            self.assertNotIn("review", found["sets"][0])
            self.assertIn(path, found["sets"][0]["engine"])
            self.assertEqual(found["engine_resources"][path], digest)
            output = self.root / "compiled-processor.zip"
            structures.stage(output, release, found, files)
            with zipfile.ZipFile(output) as archive:
                self.assertNotIn("data/" + path, archive.namelist())

            generated.write_bytes(other_newlines(generated_raw))
            loader.write_bytes(other_newlines(loader_raw))
            names, changed = structures.native_processor_registry()
            self.assertEqual(names, actual)
            self.assertNotEqual(changed, digest)
            refused = self.root / "processor-drift.zip"
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(refused, release, found, files)
            self.assertFalse(refused.exists())
            generated.write_bytes(generated_raw)
            loader.write_bytes(loader_raw)

            for bad in (
                    generated_raw.replace(b"Some(Self::MOSSIFY_10_PERCENT)",
                                          b"Some(Self::MOSSIFY_70_PERCENT)", 1),
                    generated_raw.replace(b'"minecraft:mossify_10_percent",',
                                          b'"minecraft:mossify_70_percent",', 1)):
                self.assertNotEqual(bad, generated_raw)
                generated.write_bytes(bad)
                with self.assertRaisesRegex(ValueError, "invalid pinned engine processor registry"):
                    structures.native_processor_registry()
            generated.write_bytes(generated_raw)
            bad_loader = loader_raw.replace(b"StaticProcessorList::get(name_key)",
                                            b'StaticProcessorList::get("empty")', 1)
            self.assertNotEqual(bad_loader, loader_raw)
            loader.write_bytes(bad_loader)
            with self.assertRaisesRegex(ValueError, "invalid pinned engine processor fallback"):
                structures.native_processor_registry()
            loader.write_bytes(loader_raw)

            override = self.root / "processor-override.jar"
            exact = json.dumps(dict(processors=[dict(processor_type="minecraft:nop")])).encode()
            for raw, valid in ((exact, True), (b"not JSON", False)):
                with zipfile.ZipFile(override, "w") as archive:
                    for member, value in rows.items():
                        archive.writestr("data/demo/" + member,
                                         value if isinstance(value, bytes) else json.dumps(value))
                    archive.writestr("data/" + path, raw)
                selected = Release(override, normalize=False)
                report, files = structures.inspect(selected)
                row = report["sets"][0]
                self.assertNotIn(path, row["engine"])
                if valid:
                    self.assertNotIn("review", row)
                    self.assertIn(path, row["resources"])
                    staged = self.root / "processor-override.zip"
                    structures.stage(staged, selected, report, files)
                    with zipfile.ZipFile(staged) as archive:
                        self.assertEqual(archive.read("data/" + path), raw)
                else:
                    self.assertIn(path, row["review"])

            rows["worldgen/template_pool/inn.json"]["elements"][0]["element"]["processors"] = (
                "minecraft:fixture_missing")
            report, _ = structures.inspect(self.jar("missing-compiled-processor.jar", rows))
            self.assertIn("unavailable engine resource minecraft/worldgen/processor_list/fixture_missing.json",
                          str(report["sets"][0]["review"]))

    def test_generated_static_pool_membership_and_start_guard(self):
        relative = Path("crates/pumpkin-data/src/generated")
        loader_relative = Path("crates/pumpkin-world/src/generation/structure/structures/jigsaw.rs")
        generated_raw = (structures.ASSETS.parent / relative / "template_pool.rs").read_bytes()
        loader_raw = (structures.ASSETS.parent / loader_relative).read_bytes()
        # The actual tracked native bundle is read by ordinary tests only;
        # expose no bundle data, just known membership and digest shape.
        actual, digest = structures.native_pool_registry()
        self.assertGreater(actual["minecraft:village/plains/town_centers"], 0)
        self.assertRegex(digest, r"^[0-9a-f]{64}$")

        fake = self.root / "pool-engine"
        assets = fake / "assets"
        vanilla = assets / "datapack/data"
        plains = vanilla / "minecraft/worldgen/biome/plains.json"
        plains.parent.mkdir(parents=True)
        plains.write_text("{}", encoding="utf-8")
        generated = fake / relative
        generated.mkdir(parents=True)
        source, bundle = generated / "template_pool.rs", generated / "template_pools.bin.gz"
        loader = fake / loader_relative
        loader.parent.mkdir(parents=True)
        source.write_bytes(generated_raw)
        loader.write_bytes(loader_raw)

        strings = ["minecraft:empty", "minecraft:fixture_empty", "minecraft:fixture_fallback",
                   "minecraft:fixture_house", "minecraft:fixture_list", "minecraft:fixture_feature"]
        encoded = [name.encode("utf-8") for name in strings]
        header = (struct.pack("<II", len(strings), sum(map(len, encoded)))
                  + b"".join(struct.pack("<H", len(value)) for value in encoded)
                  + b"".join(encoded))

        def frame(records, suffix=b""):
            return gzip.compress(header + struct.pack("<I", len(records))
                                 + b"".join(records) + suffix, mtime=0)

        empty = struct.pack("<HHH", 1, 0, 0)
        # One weighted rigid single element, indexed names and legacy byte.
        single = struct.pack("<HHHIBBHHB", 2, 0, 1, 3, 0, 1, 3, 0, 0)
        # The generated frame also admits list/feature encoding as opaque
        # membership; this does not assert native nested placement behavior.
        listed = struct.pack("<HHHIBBHB", 4, 0, 1, 1, 1, 2, 2, 0) + struct.pack("<BH", 3, 5)
        original = frame([empty, single, listed])
        bundle.write_bytes(original)
        rows = data()
        rows["worldgen/template_pool/square.json"]["fallback"] = "minecraft:fixture_fallback"
        release = self.jar("compiled-pool.jar", rows)
        path = "minecraft/worldgen/template_pool/fixture_fallback.json"

        with (patch.object(structures, "ASSETS", assets),
              patch.object(structures, "VANILLA", vanilla)):
            known, receipt = structures.native_pool_registry()
            self.assertEqual(known, {"minecraft:fixture_empty": 0, "minecraft:fixture_fallback": 1,
                                     "minecraft:fixture_list": 1})
            report, files = structures.inspect(release)
            self.assertNotIn("review", report["sets"][0])
            self.assertIn(path, report["sets"][0]["engine"])
            self.assertEqual(report["engine_resources"][path], receipt)
            output = self.root / "compiled-pool.zip"
            structures.stage(output, release, report, files)
            with zipfile.ZipFile(output) as archive:
                self.assertNotIn("data/" + path, archive.namelist())

            # Same valid member and different bytes cannot satisfy the old receipt.
            changed_single = single[:6] + struct.pack("<I", 4) + single[10:]
            bundle.write_bytes(frame([empty, changed_single, listed]))
            refused = self.root / "pool-drift.zip"
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(refused, release, report, files)
            self.assertFalse(refused.exists())
            for malformed in (original + original, original[:-1], frame([single, empty]),
                              frame([empty, empty]), frame([empty, single, listed], b"trailing"),
                              frame([empty, single[:10] + b"\xff" + single[11:]]),
                              frame([empty, single[:11] + b"\xff" + single[12:]]),
                              frame([empty, single[:12] + b"\xff\xff" + single[14:]])):
                bundle.write_bytes(malformed)
                with self.assertRaises(ValueError):
                    structures.native_pool_registry()
            bundle.write_bytes(original)
            source.write_bytes(other_newlines(generated_raw))
            loader.write_bytes(other_newlines(loader_raw))
            names, changed = structures.native_pool_registry()
            self.assertEqual(names, known)
            self.assertNotEqual(changed, receipt)
            with self.assertRaisesRegex(ValueError, "engine dependency changed"):
                structures.stage(refused, release, report, files)
            self.assertFalse(refused.exists())
            source.write_bytes(generated_raw)
            loader.write_bytes(loader_raw)
            bad_source = generated_raw.replace(b"map(|idx| &pools[idx])",
                                               b"map(|_| &pools[0])", 1)
            self.assertNotEqual(bad_source, generated_raw)
            source.write_bytes(bad_source)
            with self.assertRaisesRegex(ValueError, "invalid pinned engine template pool get path"):
                structures.native_pool_registry()
            source.write_bytes(generated_raw)

            # A present named override wins over generated membership,
            # even if malformed. An empty local fallback is legal.
            selected = self.root / "compiled-pool-override.jar"
            exact = json.dumps(dict(fallback="minecraft:empty", elements=[])).encode()
            for raw, valid in ((exact, True), (b"not JSON", False)):
                with zipfile.ZipFile(selected, "w") as archive:
                    for member, value in rows.items():
                        archive.writestr("data/demo/" + member,
                                         value if isinstance(value, bytes) else json.dumps(value))
                    archive.writestr("data/" + path, raw)
                local = Release(selected, normalize=False)
                override, staged_files = structures.inspect(local)
                row, = override["sets"]
                self.assertNotIn(path, row["engine"])
                if valid:
                    self.assertNotIn("review", row)
                    target = self.root / "compiled-pool-override.zip"
                    structures.stage(target, local, override, staged_files)
                    with zipfile.ZipFile(target) as archive:
                        self.assertEqual(archive.read("data/" + path), raw)
                else:
                    self.assertIn(path, row["review"])

            rows["worldgen/structure/empty_start.json"] = dict(
                rows["worldgen/structure/town.json"], start_pool="minecraft:fixture_empty")
            rows["worldgen/structure_set/town.json"]["structures"].append(
                dict(weight=1, structure="demo:empty_start"))
            bad, _ = structures.inspect(self.jar("compiled-pool-empty-start.jar", rows))
            self.assertIn("empty start pool minecraft/worldgen/template_pool/fixture_empty.json",
                          bad["sets"][0]["review"]["demo/worldgen/structure/empty_start.json"])
            # The same zero-element pool remains a legal opaque fallback.
            rows.pop("worldgen/structure/empty_start.json")
            rows["worldgen/structure_set/town.json"]["structures"].pop()
            rows["worldgen/template_pool/square.json"]["fallback"] = "minecraft:fixture_empty"
            healthy, _ = structures.inspect(self.jar("compiled-pool-empty-fallback.jar", rows))
            self.assertNotIn("review", healthy["sets"][0])

    def test_missing_invalid_or_conflicting_inputs_cannot_emit_an_archive(self):
        rows = data()
        rows["structure/inn.nbt"] = gzip.compress(b"\x0a\0\0\x09" + name("blocks") + b"\x0a\xff\xff\xff\xff")
        rows["worldgen/processor_list/processors.json"]["processors"][0]["processor_type"] = "demo:custom"
        release = self.jar("bad.jar", rows)
        report, files = structures.inspect(release)
        row, = report["sets"]
        self.assertIn("demo/structure/inn.nbt", row["review"])
        self.assertIn("demo/worldgen/processor_list/processors.json", row["review"])
        target = self.root / "blocked.zip"
        with self.assertRaisesRegex(ValueError, "unresolved"):
            structures.stage(target, release, report, files)
        self.assertFalse(target.exists())
        rows["structure/square.nbt"] = template("demo:other")
        with self.assertRaisesRegex(ValueError, "duplicate structure template"):
            structures.inspect(self.jar("collision.jar", rows))

    def test_warm_structure_reader_matches_cold_and_recovers_after_bad_frame(self):
        good = template("demo:inn", loot="demo:chests/inn")
        bad_nbt = gzip.compress(b"\x0a\0\0\x09" + name("blocks") + b"\x0a\xff\xff\xff\xff")
        f1 = bytearray(struct.pack(">I", len(good)) + good)
        f2 = bytearray(struct.pack(">I", len(bad_nbt)) + bad_nbt)
        # Temporarily clear the class-level warm scope so we measure true cold output.
        token = port_classfile._REGISTRATION_PROCESS.set(None)
        try:
            cold1 = port_classfile.read_classes("ReadStructureRefs", f1)
            cold2 = port_classfile.read_classes("ReadStructureRefs", f2)
            with patch.object(port_classfile.subprocess, "Popen", wraps=port_classfile.subprocess.Popen) as launches:
                with port_classfile.reuse_registration_process():
                    warm1 = port_classfile.read_classes("ReadStructureRefs", f1)
                    warm2 = port_classfile.read_classes("ReadStructureRefs", f2)
                    self.assertEqual(warm1, cold1)
                    self.assertEqual(warm2, cold2)
                    self.assertEqual(launches.call_count, 1)
                    # Oversized frame length terminates the stream worker; next valid request restarts cleanly.
                    oversized = bytearray(struct.pack(">I", (9 << 20)))
                    with self.assertRaisesRegex(ValueError, "ReadStructureRefs failed"):
                        port_classfile.read_classes("ReadStructureRefs", oversized)
                    recovered = port_classfile.read_classes("ReadStructureRefs", f1)
                    self.assertEqual(recovered, cold1)
                    self.assertEqual(launches.call_count, 2)
        finally:
            port_classfile._REGISTRATION_PROCESS.reset(token)
