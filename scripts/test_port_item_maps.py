"""Validate the existing positive compost-map admission at the released float boundary."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_item_maps as maps
from port_jar import Release


class ItemMaps(unittest.TestCase):
    def test_compost_probability_stays_positive_at_float_boundary(self):
        for value in (1e-50, 1e-46, {"chance": 1e-50}):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "positive f32"):
                maps.scalar(maps.COMPOST, value)
        for value in (2 ** -149, 2 ** -148, 0.3, 1):
            with self.subTest(value=value):
                # Preserve the original valid decimal and existing generated text.
                self.assertEqual(maps.scalar(maps.COMPOST, value), float(value))
        self.assertEqual(maps.scalar(maps.COMPOST, {"chance": 0.3}), 0.3)
        for value in (0, -0.1, 1.01, True):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "positive composting"):
                maps.scalar(maps.COMPOST, value)
        with self.assertRaisesRegex(ValueError, "villager"):
            maps.scalar(maps.COMPOST, {"chance": 0.3, "can_villager_compost": True})
        self.assertEqual(maps.scalar(maps.FUEL, {"burn_time": 120}), 120)

    def test_underflow_is_reviewed_and_never_generates_registration_or_steps(self):
        with tempfile.TemporaryDirectory() as directory:
            jar = Path(directory) / "float-map.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", '{"id":"demo"}')
                archive.writestr("data/" + maps.COMPOST, json.dumps({
                    "values": {"demo:tiny": 1e-50, "demo:ordinary": 0.3}}))
            review = []
            result = maps.collect(Release(jar), {"demo:tiny", "demo:ordinary"}, set(), review)
            self.assertEqual(result["compost"], {"demo:ordinary": 0.3})
            self.assertEqual([row["item"] for row in review], ["demo:tiny"])
            self.assertIn("positive f32", review[0]["reason"])
            native = maps.module(result)
            self.assertIn(b'("demo:ordinary", 0.3)', native)
            self.assertNotIn(b"demo:tiny", native)
            scenario = "\n".join(maps.steps(result))
            self.assertIn("# compost demo:ordinary", scenario)
            self.assertNotIn("demo:tiny", scenario)
