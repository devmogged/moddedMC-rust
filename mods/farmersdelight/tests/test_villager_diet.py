"""The historical release stays in ignored cache. Test probe boundaries with local data."""

import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify_villager_diet as diet


class VillagerDiet(unittest.TestCase):
    def test_unpinned_input_is_not_inspected(self):
        with tempfile.TemporaryDirectory() as directory:
            jar = Path(directory) / "demo.jar"
            jar.write_bytes(b"not the pinned JAR")
            with patch.object(diet, "Release") as inspect, self.assertRaisesRegex(ValueError, "pinned"):
                diet.index(jar)
            inspect.assert_not_called()

    def test_incomplete_or_ambiguous_setup_fails_closed(self):
        prefix = [("STATIC",), ("INT", "7"), ("ARRAY", diet.ITEM)]
        holder = ("GETSTATIC", diet.ITEMS, "SEED", diet.SUPPLIER)
        fields = {holder: "demo:seed"}

        def slot(n):
            return [("DUP",), ("INT", str(n)), holder,
                    ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
                    ("CHECKCAST", diet.ITEM), ("AASTORE",)]

        with self.assertRaisesRegex(ValueError, "setup changed"):
            diet.entries(prefix + slot(0), fields)
        with self.assertRaisesRegex(ValueError, "unresolved"):
            diet.entries(prefix + slot(0), {})
        with self.assertRaisesRegex(ValueError, "duplicate"):
            diet.entries(prefix + slot(0) + slot(1), fields)

    def test_non_food_pickups_must_have_no_nutrition_component(self):
        values = {"demo:grain": {"nutrition": 2}, "demo:seed": None}
        with (
            patch.object(diet, "index", return_value=(object(), values)),
            patch.object(diet.port_probe, "stage_releases", return_value=iter([({}, None, values)])),
            patch.object(diet.port_probe, "build_probe") as build,
        ):
            _, checks = diet.prepare([{"jar": "demo.jar"}], Path(), Path(), [])
        rows = build.call_args.args[3]
        self.assertEqual(len(checks), 6)
        for row in rows:
            key, data = row.split("\t")
            self.assertEqual(dict(json.loads(data)), {
                "#minecraft:villager_picks_up": True, "minecraft:villager_food": values[key],
            })
        diet.probe.apply_results("  ok: test port_items 0 RYYRTV\n", checks)
        self.assertEqual([r["status"] for r in checks[-2:]], ["missing membership", "different value"])


if __name__ == "__main__":
    unittest.main()
