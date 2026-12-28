"""Ordinary spawner conversion for the pinned Legendary Monsters release."""

import gzip
import hashlib
import json
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

from legendary_monsters_structures import TARGETS, checked_carriers, native_spawners, native_structure_data
from port_jar import Release
from port_structures import inspect, read_batch, templates
from test_port_structures import compound_field, string, template_block_data


ROOT = Path(__file__).resolve().parents[1]
PORT = ROOT / "mods/legendary-monsters"
JAR = ROOT / "cache/port-jars/legendary_monsters-2.2.4 MC 1.21.1.jar"


class LegendaryStructures(unittest.TestCase):
    def test_convert_only_the_custom_target(self):
        def target(kind, extra=b""):
            return compound_field("SpawnData", compound_field("entity", string("id", kind) + extra))

        kind = "legendary_monsters:bomber"
        original = target(kind)
        unchanged = target("minecraft:husk")
        # An unrelated string with the same ID is not a physical spawn target.
        comment = string("CustomName", kind)
        raw = template_block_data([["minecraft:spawner"]], [(0, original + comment), (0, unchanged)])
        result = native_spawners(raw, kind, "minecraft:creeper", 1)
        expected = target("minecraft:creeper", string("pumpkin:custom_spawn_kind", kind))
        self.assertEqual(gzip.decompress(result), gzip.decompress(raw).replace(original, expected))
        fields = read_batch(["fixture"], bytearray(struct.pack(">I", len(result)) + result))["fixture"]
        self.assertEqual(fields["spawner_entity"], ["minecraft:creeper", "minecraft:husk"])
        self.assertEqual(fields["spawner_kind"], [kind])
        with self.assertRaisesRegex(ValueError, "SpawnData count"):
            native_spawners(raw, kind, "minecraft:creeper", 2)
        with self.assertRaisesRegex(ValueError, "SpawnData count"):
            native_spawners(result, kind, "minecraft:creeper", 1)

    def test_requires_the_same_generated_carriers_and_rules(self):
        lock = json.loads((PORT / "module-lock.json").read_bytes())
        with TemporaryDirectory() as d:
            port = Path(d)
            (port / "src").mkdir()
            for name in ("module-lock.json", "entity-rules.json", "src/release_entities.rs"):
                (port / name).write_bytes((PORT / name).read_bytes())
            mappings = checked_carriers(port, lock["sha256"])
            self.assertEqual(mappings["legendary_monsters:spiky_bug"], "minecraft:silverfish")
            self.assertEqual(mappings["legendary_monsters:chorusling"], "minecraft:wither_skeleton")
            self.assertEqual(mappings["legendary_monsters:bomber"], "minecraft:creeper")
            for path in ("entity-rules.json", "src/release_entities.rs"):
                original = (port / path).read_bytes()
                (port / path).write_bytes(original + b"\n")
                with self.assertRaisesRegex(ValueError, "carrier registrations"):
                    checked_carriers(port, lock["sha256"])
                (port / path).write_bytes(original)

    def test_vanilla_jigsaw_placements_keep_the_original_projection(self):
        # All four sets use minecraft:jigsaw. Its 1.21.1 codec reads
        # start_height, not the extra height or either predicate spelling.
        for name in ("lava_eater_spawn", "skeletosaurus_nest", "soul_fortress_remains",
                     "warped_fungussus_nest"):
            path = PORT / f"resources/data/legendary_monsters/worldgen/structure/{name}.json"
            data = json.loads(path.read_bytes())
            self.assertEqual(data["type"], "minecraft:jigsaw")
            self.assertEqual(data["start_height"], {"absolute": -80})
            self.assertEqual(data["project_start_to_heightmap"], "WORLD_SURFACE_WG")
            self.assertFalse({"height", "predicate", "predicates"} & data.keys())

    @unittest.skipUnless(JAR.is_file(), "requires the pinned 2.2.4 archive and engine data")
    def test_release_keeps_vanilla_templates_and_rechecks_every_custom_spawner(self):
        source = Release(JAR, normalize=False)
        with TemporaryDirectory() as directory:
            with native_structure_data(source, PORT, directory) as native, ZipFile(JAR) as original:
                report, _ = inspect(native, port=PORT)
                self.assertTrue(report["sets"])
                self.assertFalse([s for s in report["sets"] if "review" in s])
                staged = dict(templates(native, report))
                self.assertTrue(TARGETS.keys() <= staged.keys())
                for name, data in staged.items():
                    if name not in TARGETS:
                        self.assertEqual(data, original.read(name))
                        continue
                    mob, count = TARGETS[name]
                    kind = "legendary_monsters:" + mob
                    metadata = report["templates"][name.removeprefix("data/")]
                    self.assertEqual(metadata["spawner_kind"], [kind])
                    self.assertEqual(gzip.decompress(data).count(b"pumpkin:custom_spawn_kind"), count)
            self.assertEqual(list(Path(directory).iterdir()), [])
        with JAR.open("rb") as f:
            self.assertEqual(hashlib.file_digest(f, "sha256").hexdigest(), source.sha256)
