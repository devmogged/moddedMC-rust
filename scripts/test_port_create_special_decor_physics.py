"""Guard the released material and sound metadata for three decor blocks.

This reads existing source tables and the checked-in engine block/sound
registry, not audio files, textures, a package, or an in-world mining run.
"""

import hashlib
import json
import math
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "pumpkin" / "assets"
LIMIT = 64 * 1024 * 1024
TOOL_REQUIRED = 1 << 2
# Current physical donor, released material donor, released sound donor, table.
TARGETS = {
    "industrial_iron_block": ("iron_block", "gold_block", "netherite_block", "BLOCKS"),
    "weathered_iron_block": ("iron_block", "gold_block", "netherite_block", "BLOCKS"),
    "rose_quartz_block": ("amethyst_block", "amethyst_block", "deepslate", "PILLARS"),
}
SOUND_NAMES = {
    "netherite_block": "minecraft:netherite_block",
    "deepslate": "minecraft:deepslate",
}


class CreateSpecialDecorPhysicsTests(unittest.TestCase):
    def test_special_decor_physics_matches_released_properties(self):
        # Create's palettesIronBlock starts with SharedProperties.softMetal
        # (GOLD_BLOCK), then sets NETHERITE_BLOCK sound and requires a correct
        # tool. ROSE_QUARTZ_BLOCK starts with AMETHYST_BLOCK and explicitly
        # uses DEEPSLATE sound and correct-tool drops.
        source = (ROOT / "mods" / "create" / "src" / "decor_data.rs").read_text(
            encoding="utf-8"
        )
        rows = {}
        for table, next_table in (("BLOCKS", "PILLARS"), ("PILLARS", "ITEMS")):
            section = source.split(f"pub const {table}", 1)[1].split(
                f"pub const {next_table}", 1
            )[0]
            for path, donor in re.findall(
                r'\(\s*"([^"]+)"\s*,\s*"[^"]+"\s*,\s*"minecraft:([^"]+)"', section
            ):
                self.assertNotIn(path, rows)
                rows[path] = (donor, table)
        for path, (physical, _, _, table) in TARGETS.items():
            self.assertEqual(rows[path], (physical, table), path)

        with (ASSETS / "blocks.json").open("rb") as handle:
            raw = handle.read(LIMIT + 1)
        self.assertLessEqual(len(raw), LIMIT)
        blob = hashlib.sha1(
            f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
        ).hexdigest()
        data = json.loads(raw)
        facts = {}
        for donor in sorted({donor for row in TARGETS.values() for donor in row[:3]}):
            matched = [block for block in data["blocks"] if block["name"] == donor]
            self.assertEqual(len(matched), 1, donor)
            block = matched[0]
            defaults = [
                state for state in block["states"] if state["id"] == block["default_state_id"]
            ]
            self.assertEqual(len(defaults), 1, donor)
            state = defaults[0]
            for key in ("hardness", "blast_resistance"):
                self.assertIn(type(block[key]), (int, float), key)
                self.assertTrue(math.isfinite(block[key]), key)
                self.assertGreaterEqual(block[key], 0, key)
            self.assertIs(type(block["block_flags"]), int)
            self.assertIs(type(state["state_flags"]), int)
            index = state.get("sound_type")
            if index is None:
                index = block.get("sound_type", 255)
            self.assertIs(type(index), int)
            self.assertGreaterEqual(index, 0)
            self.assertLess(index, len(data["sound_types"]))
            sound = data["sound_types"][index]
            for key in ("volume", "pitch"):
                self.assertIn(type(sound[key]), (int, float), key)
                self.assertTrue(math.isfinite(sound[key]), key)
            for key in ("name", "break_sound", "step_sound", "place_sound",
                        "hit_sound", "fall_sound"):
                self.assertIs(type(sound[key]), str, key)
                self.assertTrue(sound[key], key)
            if donor in SOUND_NAMES:
                self.assertEqual(sound["name"], SOUND_NAMES[donor], donor)
            facts[donor] = {
                "hardness": block["hardness"],
                "blast_resistance": block["blast_resistance"],
                "tool_required": bool((block["block_flags"] | state["state_flags"]) & TOOL_REQUIRED),
                "default_state_id": state["id"],
                "sound_type_index": index,
                "sound": {
                    key: sound[key]
                    for key in ("name", "volume", "pitch", "break_sound", "step_sound",
                                "place_sound", "hit_sound", "fall_sound")
                },
            }

        # The actual original diagnostic 411af235/job 161699931115
        # proved differences for all three registered blocks. Keep that
        # immutable donor receipt. Verify the explicit field policy against
        # the raw released material and sound donors, not the disproved
        # inherited profiles. The physical carriers themselves are unchanged.
        product = (ROOT / "mods" / "create" / "src" / "decor.rs").read_text(
            encoding="utf-8"
        )
        policy = product.split("const SPECIAL_DECOR_PHYSICS", 1)[1].split(
            "];", 1
        )[0]
        authored = {}
        for path, physical, hardness, blast, tool, sound in re.findall(
            r'\(\s*"([^"]+)",\s*"minecraft:([^"]+)",\s*'
            r'\(\s*([0-9.]+),\s*([0-9.]+),\s*(true|false),\s*'
            r'"minecraft:([^"]+)"\s*,?\s*\),\s*\)',
            policy,
        ):
            self.assertNotIn(path, authored)
            authored[path] = (physical, float(hardness), float(blast), tool == "true", sound)
        self.assertEqual(set(authored), set(TARGETS))

        observed = {}
        expected = {}
        inherited = {}
        fields = ("hardness", "blast_resistance", "tool_required", "sound")
        for path, (physical, material, sound, _) in TARGETS.items():
            source, hardness, blast, tool, sound_from = authored[path]
            self.assertEqual(source, physical, path)
            self.assertEqual(sound_from, sound, path)
            self.assertIn(sound_from, facts, path)
            inherited[path] = {key: facts[physical][key] for key in fields}
            observed[path] = {
                "hardness": hardness,
                "blast_resistance": blast,
                "tool_required": tool,
                "sound": facts[sound_from]["sound"],
            }
            expected[path] = {
                "hardness": facts[material]["hardness"],
                "blast_resistance": facts[material]["blast_resistance"],
                "tool_required": True,
                "sound": facts[sound]["sound"],
            }
        self.maxDiff = 10000
        self.assertEqual(
            observed, expected,
            f"pinned blocks.json={blob}; exact donor facts={json.dumps(facts, sort_keys=True)}; "
            f"actual inherited physics={json.dumps(inherited, sort_keys=True)}; "
            f"authored explicit physics={json.dumps(observed, sort_keys=True)}; "
            f"released donor-based target={json.dumps(expected, sort_keys=True)}",
        )


if __name__ == "__main__":
    unittest.main()
