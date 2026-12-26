"""Mod-local verifier's probe fields; synthetic, no original release required."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify_villager_diet as verifier


class FarmerProbeTests(unittest.TestCase):
    def test_unpinned_input_is_not_opened_as_archive(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "demo.jar"
            path.write_bytes(b"not the pinned release")
            with self.assertRaisesRegex(ValueError, "pinned"):
                verifier.index(path)

    def test_non_food_pickups_require_absent_nutrition(self):
        values = {"demo:grain": {"nutrition": 2}, "demo:seed": None}
        with (
            patch.object(verifier, "index", return_value=(object(), values)),
            patch.object(verifier.port_probe, "stage_releases", return_value=iter([({}, None, values)])),
            patch.object(verifier.port_probe, "build_probe") as build,
        ):
            _, checks = verifier.prepare([{"jar": "demo.jar"}], Path(), Path(), [])
        self.assertEqual(len(checks), 6)
        for row in build.call_args.args[3]:
            key, data = row.split("\t")
            self.assertEqual(dict(json.loads(data)), {
                "#minecraft:villager_picks_up": True, "minecraft:villager_food": values[key],
            })
        verifier.probe.apply_results("  ok: test port_items 0 RYYRTV\n", checks)
        self.assertEqual([row["status"] for row in checks[-2:]], ["missing membership", "different value"])


if __name__ == "__main__":
    unittest.main()
