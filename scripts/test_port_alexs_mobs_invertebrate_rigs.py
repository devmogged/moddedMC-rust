"""No upstream game assets are embedded in this test."""
import copy
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import alexs_mobs_invertebrate_rigs as rigs
import test_port_alexs_mobs_coats as common


class Invertebrates(unittest.TestCase):
    def test_manifest_covers_exact_species_and_all_reviewed_inputs(self):
        self.assertEqual(set(rigs.PROFILES), {
            "banana_slug", "leafcutter_ant", "tarantula_hawk",
            "warped_mosco", "enderiophage", "mimicube", "comb_jelly",
            "endergrade", "flutter"})
        manifest = rigs.inputs()
        self.assertEqual(len(rigs.MODELS), 12)
        self.assertEqual(len(rigs.RENDERERS), 9)
        self.assertEqual(len(rigs.TEXTURES), 36)
        self.assertEqual(len(manifest), 64)
        for digest in manifest.values():
            self.assertRegex(digest, r"^[0-9a-f]{40}$")

    def test_cycles_are_bounded_and_unique(self):
        for cls in rigs.MODELS:
            rows = rigs.cycles(cls)
            keys = {(r["part"], r["axis"], r["clock"]) for r in rows}
            self.assertEqual(len(keys), len(rows))
            for row in rows:
                self.assertGreaterEqual(row["amplitude"], 0)
                self.assertLessEqual(row["amplitude"], 16)
        ant = rigs.cycles("LeafcutterAnt")
        left = next(row for row in ant if row["part"] == "legback_left"
                    and row["axis"] == "yaw")
        self.assertTrue(left["inverted"])
        self.assertEqual(left["bias"], .2)
        self.assertEqual(left["phase"], 2)

    def test_bad_blob_traversal_and_missing_files_fail_closed(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "sample.java").write_bytes(b"reviewed\r\n")
            digest = rigs.blob(b"reviewed\n")
            self.assertEqual(rigs.checked(root, "sample.java", digest),
                             b"reviewed\n")
            with self.assertRaises(ValueError):
                rigs.checked(root, "sample.java", "0" * 40)
            with self.assertRaises(OSError):
                rigs.checked(root, "absent.java", digest)
            child = root / "child"
            child.mkdir()
            with self.assertRaises(ValueError):
                rigs.checked(child, "../sample.java", digest)

    def test_geometry_grid_conversion_updates_all_local_distances(self):
        model = {
            "texture_size": [32, 32],
            "parts": [
                {"name": "root", "pivot": [0, 24, 0], "cubes": []},
                {"name": "body", "parent": "root", "pivot": [1, 2, 3],
                 "cubes": [{"uv": [1, 2], "origin": [-1, 0, 1],
                            "size": [2, 3, 4], "inflate": .25}]}],
            "keyframes": {"bite": [{"ticks": 5, "transforms": [
                {"operation": "move", "part": "body", "value": [0, 0, -5]},
                {"operation": "rotate", "part": "body", "value": [1, 0, 0]}]}]},
        }
        rigs.rescale_geometry(model, 4)
        self.assertEqual(model["texture_size"], [128, 128])
        self.assertEqual(model["parts"][0]["pivot"], [0, 24, 0])
        self.assertEqual(model["parts"][1]["pivot"], [4, 8, 12])
        self.assertEqual(model["parts"][1]["cubes"][0]["uv"], [4, 8])
        operations = model["keyframes"]["bite"][0]["transforms"]
        self.assertEqual(operations[0]["value"], [0, 0, -20])
        self.assertEqual(operations[1]["value"], [1, 0, 0])

    def test_unknown_channel_and_unlisted_material_rejected(self):
        data = {"parts": [{"name": "root", "cubes": []}],
                "textures": ["alexsmobs:textures/entity/test.png"],
                "keyframes": {}, "cycles": []}
        rigs.validate(data)
        bad = copy.deepcopy(data)
        bad["cycles"] = rigs.cycles("BananaSlug")
        with self.assertRaises(ValueError):
            rigs.validate(bad)
        bad = copy.deepcopy(data)
        bad["materials"] = {"bad": {"texture": "missing", "parts": ["root"]}}
        with self.assertRaises(ValueError):
            rigs.validate(bad)

    @unittest.skipUnless(os.environ.get("ALEX_INVERTEBRATE_SOURCE"),
                         "requires ignored pinned Alex's Mobs source")
    def test_original_inputs_and_combined_descriptors(self):
        root = Path(os.environ["ALEX_INVERTEBRATE_SOURCE"])
        for kind in rigs.PROFILES:
            with self.subTest(kind=kind):
                data, pixels = rigs.prepare(kind, root, common.staging.model_data)
                rigs.validate(data)
                self.assertEqual(len(pixels), len(rigs.stems(kind)))
                self.assertEqual(json.loads(json.dumps(data)), data)
                names = {p["name"] for p in data["parts"]}
                if kind == "leafcutter_ant":
                    self.assertIn("queen_legront_left", names)
                    self.assertEqual(len(names), 28)
                    self.assertEqual(data["texture_size"], [128, 128])
                    self.assertEqual(len(data["cycles"]), 34)
                elif kind == "tarantula_hawk":
                    self.assertIn("baby_head", names)
                elif kind == "flutter":
                    self.assertIn("potted_pot", names)
                elif kind == "comb_jelly":
                    self.assertIn("stripe_inner_body", names)
                    self.assertEqual(len(data["keyframes"]["swim"]), 63)
                elif kind == "warped_mosco":
                    self.assertEqual(len(data["keyframes"]), 5)


if __name__ == "__main__":
    unittest.main()
