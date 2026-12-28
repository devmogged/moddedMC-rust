"""Pinned local registry diagnostic for Wild Rice's tall-grass physical donor.

No game, package, original assets, or external archive is read.
"""

import hashlib
import json
from pathlib import Path
import unittest


ASSETS = Path(__file__).resolve().parents[1] / "engine" / "pumpkin" / "assets"
LIMIT = 64 * 1024 * 1024
BLOCKS_BLOB = "1a75aeec0795c1296facb27df665042de465fb5f"
TOOL_REQUIRED = 1 << 2


class WildRiceMaterialDonorTests(unittest.TestCase):
    def test_pinned_tall_grass_physics_and_current_seagrass_divergence(self):
        version = json.loads((ASSETS / "game_version.json").read_text(encoding="utf-8"))
        self.assertEqual(version["id"], "26.4.1")
        self.assertEqual((version["data_pack_major"], version["data_pack_minor"]), (129, 0))
        with (ASSETS / "blocks.json").open("rb") as handle:
            raw = handle.read(LIMIT + 1)
        self.assertLessEqual(len(raw), LIMIT)
        blob = hashlib.sha1(
            f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
        ).hexdigest()
        self.assertEqual(blob, BLOCKS_BLOB)
        data = json.loads(raw)

        def donor(name):
            blocks = [block for block in data["blocks"] if block["name"] == name]
            self.assertEqual(len(blocks), 1, name)
            block = blocks[0]
            self.assertIn(type(block["hardness"]), (int, float))
            self.assertIn(type(block["blast_resistance"]), (int, float))
            self.assertIs(type(block["block_flags"]), int)
            states = block["states"]
            self.assertEqual(sum(s["id"] == block["default_state_id"] for s in states), 1)
            profiles = []
            for state in states:
                self.assertIs(type(state["state_flags"]), int)
                flags = block["block_flags"] | state["state_flags"]
                sound = state.get("sound_type")
                if sound is None:
                    sound = block.get("sound_type", 255)
                self.assertIs(type(sound), int)
                self.assertGreaterEqual(sound, 0)
                self.assertLess(sound, len(data["sound_types"]))
                profile = data["sound_types"][sound]["name"]
                self.assertIsInstance(profile, str)
                profiles.append((
                    block["hardness"], block["blast_resistance"],
                    bool(flags & TOOL_REQUIRED), profile,
                ))
            return profiles

        tall_grass = donor("tall_grass")
        seagrass = donor("seagrass")
        receipt = f"blocks.json={blob}; tall_grass={tall_grass}; seagrass={seagrass}"
        # These expectations are unqualified until the exact ordinary job passes.
        self.assertEqual(len(tall_grass), 2, receipt)
        self.assertEqual(tall_grass, [(0.0, 0.0, False, "minecraft:grass")] * 2, receipt)
        self.assertEqual(len(seagrass), 1, receipt)
        self.assertNotEqual(seagrass[0], tall_grass[0], receipt)


if __name__ == "__main__":
    unittest.main()
