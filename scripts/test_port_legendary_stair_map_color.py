"""Verify current pinned vanilla donor facts for the two Legendary stair map colors."""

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
        # The old draft verified these facts at 26.3. This test alone rechecks
        # the current block/state schema before changing any native stair material.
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
        # 26.4.1 moves constant hardness, instrument, tool flags and entity type
        # to the Block record. Codegen ORs block_flags into each state_flags.
        self.assertEqual((donor["block_flags"] | source["state_flags"]) & (1 << 2), 1 << 2)
        # An absent/null per-state sound inherits its block sound; the registry
        # index can shift between versions. Retain the exact donor sound set.
        sound_index = source.get("sound_type")
        if sound_index is None:
            sound_index = donor.get("sound_type", 255)
        self.assertIs(type(sound_index), int)
        self.assertGreaterEqual(sound_index, 0)
        self.assertLess(sound_index, len(metadata["sound_types"]))
        sound_name = metadata["sound_types"][sound_index]["name"]
        self.assertEqual(sound_name, "minecraft:dripstone_block")
        self.assertEqual(len(carrier["states"]), 80)
        self.assertEqual(donor["instrument"], "basedrum")
        self.assertEqual(carrier["instrument"], "basedrum")
        # The native codegen sets IS_WATERLOGGED; the raw extractor does
        # not store this bit. Bind the actual property hashes and mixed-radix
        # slot order, just as the pinned block codegen derives the wet bit.
        properties = json.loads((ASSETS / "properties.json").read_text(encoding="utf-8"))
        by_hash = {prop["hash_key"]: prop for prop in properties}
        self.assertEqual(len(by_hash), len(properties))
        slots = [by_hash[key] for key in carrier["properties"]]
        names = [prop["serialized_name"] for prop in slots]
        expected = {
            "facing": ["north", "south", "west", "east"],
            "half": ["top", "bottom"],
            "shape": ["straight", "inner_left", "inner_right", "outer_left", "outer_right"],
        }
        self.assertEqual(len(names), 4)
        self.assertEqual(set(names), {*expected, "waterlogged"})
        sizes = []
        for prop in slots:
            name = prop["serialized_name"]
            if name == "waterlogged":
                self.assertEqual(prop["type"], "boolean")
                sizes.append(2)
            else:
                self.assertEqual(prop["type"], "enum")
                self.assertEqual(prop["values"], expected[name])
                sizes.append(len(expected[name]))
        self.assertEqual(math.prod(sizes), len(carrier["states"]))
        stride = math.prod(sizes[names.index("waterlogged") + 1 :])
        wet = [(index // stride) % 2 == 0 for index in range(len(carrier["states"]))]
        self.assertEqual(sum(wet), 40)
        self.assertEqual(len(wet) - sum(wet), 40)
        state_ids = [state["id"] for state in carrier["states"]]
        self.assertEqual(state_ids, list(range(state_ids[0], state_ids[0] + len(state_ids))))
        self.assertFalse(wet[state_ids.index(carrier["default_state_id"])])
        # A block-level optional entity type applies to all its states.
        self.assertIn(carrier.get("block_entity_type"), (None, 65535))
        self.assertGreater(
            len({tuple(state["collision_shapes"]) for state in carrier["states"]}), 1
        )

        blob = hashlib.sha1(
            f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
        ).hexdigest()
        print(
            "Legendary copied stair map color: "
            f"pinned block-data blob={blob}; stone({carrier['map_color']}) -> "
            f"terracotta_brown({donor['map_color']}); "
            f"all 80 carrier instruments and donor={donor['instrument']}; "
            f"donor sound={sound_name} (index {sound_index}), "
            f"hardness={donor['hardness']}, blast resistance={donor['blast_resistance']}; "
            f"tool required=True; unchanged motion={motion}; "
            f"wet/dry carrier states={sum(wet)}/{len(wet) - sum(wet)}"
        )


if __name__ == "__main__":
    unittest.main()
