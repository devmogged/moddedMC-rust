"""Check the current vanilla donors used by Create's three released metal bars.

This is an ordinary metadata test only. It reads the pinned engine's checked-in
block and property registry, not a release jar, resource pack, recording, or run.
"""

import hashlib
import itertools
import json
import math
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "pumpkin" / "assets"
LIMIT = 64 * 1024 * 1024
TOOL_REQUIRED = 1 << 2
HAS_RANDOM_TICKS = 1 << 9
IS_WATERLOGGED = 1 << 14
PROPERTY_NAMES = ("east", "north", "south", "waterlogged", "west")


class CreateMetalBarsDonorTests(unittest.TestCase):
    def test_current_copper_bars_match_release_iron_bars_and_copper_sound(self):
        # Release MetalBarsGen.createBars starts from Blocks.IRON_BARS and
        # changes only SoundType.COPPER and individual map colors. Current
        # decor::register_connected_block uses copper_bars for both the physical
        # states and the material donor. Current native content copies the
        # donor's default sound/tool flag and uses its block material; map
        # colors are overridden and random ticking is explicitly disabled.
        with (ASSETS / "blocks.json").open("rb") as handle:
            raw = handle.read(LIMIT + 1)
        self.assertLessEqual(len(raw), LIMIT)
        blob = hashlib.sha1(
            f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
        ).hexdigest()
        data = json.loads(raw)
        props = json.loads((ASSETS / "properties.json").read_text(encoding="utf-8"))
        by_hash = {prop["hash_key"]: prop for prop in props}
        self.assertEqual(len(by_hash), len(props))

        def unique_block(name):
            matches = [block for block in data["blocks"] if block["name"] == name]
            self.assertEqual(len(matches), 1, name)
            return matches[0]

        def default_state(block):
            matches = [
                state for state in block["states"] if state["id"] == block["default_state_id"]
            ]
            self.assertEqual(len(matches), 1, block["name"])
            return matches[0]

        def selector_states(block):
            slots = [by_hash[key] for key in block["properties"]]
            names = [prop["serialized_name"] for prop in slots]
            self.assertEqual(len(names), 5, block["name"])
            self.assertEqual(set(names), set(PROPERTY_NAMES), block["name"])
            self.assertTrue(all(prop["type"] == "boolean" for prop in slots))
            states = block["states"]
            self.assertEqual(len(states), 32, block["name"])
            first = states[0]["id"]
            self.assertEqual([state["id"] for state in states], list(range(first, first + 32)))
            # Pinned codegen derives raw state indices in property-slot order,
            # with true before false for boolean slots.
            result = {
                tuple(dict(zip(names, values))[name] for name in PROPERTY_NAMES): state
                for values, state in zip(itertools.product((True, False), repeat=5), states)
            }
            self.assertEqual(len(result), 32)
            self.assertEqual(result[(False,) * 5]["id"], block["default_state_id"])
            return result

        def sound(block):
            index = default_state(block).get("sound_type")
            if index is None:
                index = block.get("sound_type", 255)
            self.assertIs(type(index), int)
            self.assertGreaterEqual(index, 0)
            self.assertLess(index, len(data["sound_types"]))
            profile = data["sound_types"][index]
            for field in ("volume", "pitch"):
                self.assertIn(type(profile[field]), (int, float), field)
                self.assertTrue(math.isfinite(profile[field]), field)
            return {
                key: profile[key]
                for key in ("name", "volume", "pitch", "break_sound", "step_sound",
                            "place_sound", "hit_sound", "fall_sound")
            }

        def shapes(state, field):
            indices = state[field]
            self.assertIsInstance(indices, list)
            values = []
            for index in indices:
                self.assertIs(type(index), int)
                self.assertGreaterEqual(index, 0)
                self.assertLess(index, len(data["shapes"]))
                values.append(json.dumps(data["shapes"][index], sort_keys=True))
            # Shape entries are a union of boxes; their ordering and global
            # table indices are not geometry.
            return tuple(sorted(values))

        def flags(block, state, wet):
            # The pinned codegen combines block and state flags and derives the
            # wet bit. Native content then copies the donor's default tool bit
            # and explicitly clears random ticking for this registration.
            value = (block["block_flags"] | state["state_flags"]) & ~(
                TOOL_REQUIRED | HAS_RANDOM_TICKS | IS_WATERLOGGED
            )
            donor = default_state(block)
            value |= (block["block_flags"] | donor["state_flags"]) & TOOL_REQUIRED
            if wet:
                value |= IS_WATERLOGGED
            return value

        iron = unique_block("iron_bars")
        copper = unique_block("copper_bars")
        reference_sound = sound(unique_block("copper_block"))
        self.assertEqual(reference_sound["name"], "minecraft:copper")
        observed_sound = sound(copper)
        old_states, new_states = selector_states(iron), selector_states(copper)
        differences = {}
        for field in (
            "hardness", "blast_resistance", "slipperiness", "velocity_multiplier",
            "jump_velocity_multiplier", "instrument", "piston_behavior",
        ):
            if iron[field] != copper[field]:
                differences[field] = [iron[field], copper[field]]
        for field in ("bounce_restitution", "fall_distance_reduction"):
            if iron.get(field, 0.0) != copper.get(field, 0.0):
                differences[field] = [iron.get(field, 0.0), copper.get(field, 0.0)]
        for block in (iron, copper):
            self.assertIn(block.get("block_entity_type"), (None, 65535))
        if observed_sound != reference_sound:
            differences["sound"] = [reference_sound, observed_sound]

        for selector, old in old_states.items():
            new = new_states[selector]
            wet = selector[PROPERTY_NAMES.index("waterlogged")]
            pairs = {
                "effective_flags": (flags(iron, old, wet), flags(copper, new, wet)),
                "side_flags": (old["side_flags"], new["side_flags"]),
                "luminance": (old["luminance"], new["luminance"]),
                "opacity": (old.get("opacity") or 0, new.get("opacity") or 0),
            }
            for field in ("collision_shapes", "visual_shapes", "outline_shapes"):
                pairs[field] = (shapes(old, field), shapes(new, field))
            for field, (expected, observed) in pairs.items():
                if expected == observed:
                    continue
                if field not in differences:
                    differences[field] = {
                        "selectors": 0,
                        "first": dict(zip(PROPERTY_NAMES, selector)),
                        "expected": expected,
                        "actual": observed,
                    }
                differences[field]["selectors"] += 1

        # A red result here identifies the concrete current donor mismatch.
        # Do not amend or loosen this oracle simply to obtain green CI before
        # the actual metadata and source contract have been reviewed.
        self.maxDiff = 12000
        self.assertEqual(
            differences, {},
            f"pinned blocks.json blob={blob}; expected iron-bars properties and copper sound, "
            "actual copper_bars donor; map color and custom random tick policy excluded",
        )


if __name__ == "__main__":
    unittest.main()
