"""Diagnostic for two blocked Farmer's Delight physical donor corrections.

Read only the exact checked-in engine registry from the ordinary CI checkout.
This is not a game, package, media, or external archive test.
"""

import hashlib
import json
from pathlib import Path
import unittest


ASSETS = Path(__file__).resolve().parents[1] / "engine" / "pumpkin" / "assets"
LIMIT = 64 * 1024 * 1024
BLOCKS_BLOB = "1a75aeec0795c1296facb27df665042de465fb5f"
TOOL_REQUIRED = 1 << 2


class FarmersDelightMaterialDonorTests(unittest.TestCase):
    def test_pinned_wheat_dirt_tool_flags_and_wheat_crop_sound(self):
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
            states = [state for state in block["states"] if state["id"] == block["default_state_id"]]
            self.assertEqual(len(states), 1, name)
            state = states[0]
            # Pinned codegen combines block/state flags and takes a state sound
            # override or the block default; native copy_material keeps the tool bit.
            self.assertIs(type(block["block_flags"]), int)
            self.assertIs(type(state["state_flags"]), int)
            flags = block["block_flags"] | state["state_flags"]
            sound = state.get("sound_type")
            if sound is None:
                sound = block.get("sound_type", 255)
            self.assertIs(type(sound), int)
            self.assertGreaterEqual(sound, 0)
            self.assertLess(sound, len(data["sound_types"]))
            profile = data["sound_types"][sound]
            self.assertIsInstance(profile["name"], str)
            return flags, profile["name"]

        wheat = donor("wheat")
        dirt = donor("dirt")
        receipt = f"blocks.json={blob}; wheat(flags,sound)={wheat}; dirt(flags,sound)={dirt}"
        # These are hypotheses to qualify on the exact pinned registry before
        # either previously held product correction is proposed.
        self.assertEqual(wheat[0] & TOOL_REQUIRED, 0, receipt)
        self.assertEqual(dirt[0] & TOOL_REQUIRED, 0, receipt)
        self.assertEqual(wheat[1], "minecraft:crop", receipt)


if __name__ == "__main__":
    unittest.main()
