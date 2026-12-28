import io
import json
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import alexs_mobs_armor as armor


class ArmorTests(unittest.TestCase):
    def fixture(self, bad=None):
        archive = ZipFile(io.BytesIO(), "w")
        self.addCleanup(archive.close)
        reviewed = {}
        for key, (item, layer, _) in armor.ARMOR.items():
            data = item.encode()
            reviewed[key] = (item, layer, armor.blob_id(data))
            if bad == "missing" and key == "emu":
                continue
            archive.writestr(
                armor.ROOT + f"textures/armor/{item}.png",
                b"changed" if bad == "drift" and key == "emu" else data,
            )
        return archive, reviewed

    def test_exact_default_layers_and_original_bytes(self):
        pack, reviewed = self.fixture()
        with patch.object(armor, "ARMOR", reviewed):
            armor.add_armor(pack)
        root = armor.ROOT
        self.assertEqual(
            json.loads(pack.read(root + "moddedmc/local_equipment.json")),
            ["centipede", "crocodile", "emu"],
        )
        self.assertEqual(len(pack.namelist()), 10)
        for key, (item, layer, _) in reviewed.items():
            definition = json.loads(pack.read(root + f"equipment/{key}.json"))
            expected = "humanoid" if key == "crocodile" else "humanoid_leggings"
            self.assertEqual(layer, expected)
            self.assertEqual(definition, {
                "layers": {expected: [{"texture": f"alexsmobs:{key}"}]}
            })
            self.assertEqual(
                pack.read(root + f"textures/entity/equipment/{layer}/{key}.png"),
                item.encode(),
            )

    def test_one_catalog_includes_headgear_and_default_layers(self):
        pack, reviewed = self.fixture()
        hats = {"fedora", "sombrero", "moose_headgear", "spiked_turtle_shell", "froststalker_helmet"}
        with patch.object(armor, "ARMOR", reviewed):
            armor.add_armor(pack, hats)
        root = armor.ROOT + "moddedmc/"
        self.assertEqual(json.loads(pack.read(root + "local_equipment.json")),
                         sorted(hats.union(reviewed)))
        self.assertEqual(json.loads(pack.read(root + "local_client_assets.json")),
                         {"equipment_overlays": True})
        self.assertEqual(len(set(pack.namelist())), len(pack.namelist()))

    def test_missing_changed_and_collision_fail_before_emission(self):
        for bad in ("missing", "drift", "collision"):
            with self.subTest(bad=bad):
                pack, reviewed = self.fixture(bad)
                if bad == "collision":
                    pack.writestr(armor.ROOT + "equipment/emu.json", b"owned")
                before = pack.namelist()
                with patch.object(armor, "ARMOR", reviewed):
                    with self.assertRaises((ValueError, KeyError)):
                        armor.add_armor(pack)
                self.assertEqual(pack.namelist(), before)
