"""Verify the pinned native donor facts for the two Legendary stair map colors."""

import hashlib
import json
import math
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "pumpkin" / "assets"


class LegendaryStairMapColorTests(unittest.TestCase):
    def test_pinned_dripstone_map_color_and_unchanged_instrument(self):
        # Actual checked-in vanilla block metadata, not an original mod archive
        # or downloaded asset. The ordinary Scripts job checks out the pin.
        with (ASSETS / "blocks.json").open("rb") as handle:
            raw = handle.read(64 * 1024 * 1024 + 1)
        self.assertLessEqual(len(raw), 64 * 1024 * 1024)
        metadata = json.loads(raw)
        blocks = metadata["blocks"]

        def block(name):
            matching = [entry for entry in blocks if entry["name"] == name]
            self.assertEqual(len(matching), 1, name)
            return matching[0]

        donor = block("dripstone_block")
        carrier = block("stone_stairs")
        self.assertEqual(donor["map_color"], 48)
        self.assertEqual(carrier["map_color"], 11)
        colors = json.loads((ASSETS / "map_colors.json").read_text(encoding="utf-8"))
        for name, expected in (("stone", 11), ("terracotta_brown", 48)):
            matched = [color for color in colors if color["name"] == name]
            self.assertEqual(len(matched), 1, name)
            self.assertEqual(matched[0]["id"], expected)

        # The old physical donor already supplies the same instrument and
        # motion values. A per-state map override can correct the sole
        # identified material discrepancy without adding a mining delegate.
        required = ("slipperiness", "velocity_multiplier", "jump_velocity_multiplier")
        default_zero = ("bounce_restitution", "fall_distance_reduction")
        motion = {}
        for field in required + default_zero:
            old = carrier[field] if field in required else carrier.get(field, 0.0)
            new = donor[field] if field in required else donor.get(field, 0.0)
            for value in (old, new):
                self.assertIn(type(value), (int, float), field)
                self.assertTrue(math.isfinite(value), field)
            self.assertEqual(old, new, field)
            motion[field] = old

        self.assertEqual(donor["hardness"], 1.5)
        self.assertEqual(donor["blast_resistance"], 1.0)
        matching = [
            state for state in donor["states"] if state["id"] == donor["default_state_id"]
        ]
        self.assertEqual(len(matching), 1)
        source = matching[0]
        self.assertEqual(source["hardness"], 1.5)
        self.assertEqual(source["sound_type"], 104)
        self.assertEqual(source["state_flags"] & (1 << 2), 1 << 2)
        self.assertEqual(len(carrier["states"]), 80)
        self.assertEqual(source["instrument"], "basedrum")
        self.assertEqual({state["instrument"] for state in carrier["states"]}, {"basedrum"})
        self.assertEqual(
            sum(bool(state["state_flags"] & (1 << 13)) for state in carrier["states"]), 40
        )
        self.assertTrue(
            all(state.get("block_entity_type") in (None, 65535) for state in carrier["states"])
        )
        self.assertGreater(
            len({tuple(state["collision_shapes"]) for state in carrier["states"]}), 1
        )

        blob = hashlib.sha1(
            f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
        ).hexdigest()
        print(
            "Legendary copied stair map color: "
            f"pinned block-data blob={blob}; stone(11) -> terracotta_brown(48); "
            f"all 80 carrier instruments and donor={source['instrument']}; "
            f"unchanged motion={motion}"
        )


if __name__ == "__main__":
    unittest.main()
