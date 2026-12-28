"""Guard released full-palette hardness and retained physical-donor fields.

Only checked-in block metadata from the exact engine submodule is read.
This is a source/metadata regression, not a packaged or in-world mining test.
"""

import hashlib
import json
import math
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "pumpkin" / "assets"
TOOL_REQUIRED = 1 << 2
LIMIT = 64 * 1024 * 1024
RELEASE_HARDNESS = 1.25
FAMILY_DONORS = {
    "asurine": "deepslate",
    "crimsite": "deepslate",
    "limestone": "sandstone",
    "ochrum": "calcite",
    "veridium": "tuff",
}


class CreateFullPaletteHardnessTests(unittest.TestCase):
    def test_full_palette_hardness_preserves_exact_physical_donor_fields(self):
        # Released AllPaletteStoneTypes applies destroyTime(1.25f) to these
        # five base families, and PalettesVariantEntry copies that property
        # into the full block patterns. Current full/pillar registration uses
        # the following physical donors with the explicit released override.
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
                rows[path] = donor
        for family, donor in FAMILY_DONORS.items():
            for path in (
                family,
                f"cut_{family}",
                f"polished_cut_{family}",
                f"cut_{family}_bricks",
                f"small_{family}_bricks",
                f"layered_{family}",
                f"{family}_pillar",
            ):
                self.assertEqual(rows[path], donor, path)

        with (ASSETS / "blocks.json").open("rb") as handle:
            raw = handle.read(LIMIT + 1)
        self.assertLessEqual(len(raw), LIMIT)
        blob = hashlib.sha1(
            f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
        ).hexdigest()
        data = json.loads(raw)
        evidence = {}
        for donor in sorted(set(FAMILY_DONORS.values())):
            matched = [block for block in data["blocks"] if block["name"] == donor]
            self.assertEqual(len(matched), 1, donor)
            block = matched[0]
            defaults = [
                state for state in block["states"] if state["id"] == block["default_state_id"]
            ]
            self.assertEqual(len(defaults), 1, donor)
            state = defaults[0]
            # Native block definitions copy the block-level hardness/resistance
            # and the physical donor default state's sound/tool requirement.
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
            evidence[donor] = {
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

        # The initial test (ee005b27, Scripts job 161651793788) genuinely
        # failed: the pinned donors inherit 0.75/3.0/0.8/1.5, not the
        # released hardness 1.25. Preserve that immutable receipt. The product
        # now overrides only hardness; compare its preserved donor fields to
        # the actual raw metadata rather than asserting inherited hardness.
        product = (ROOT / "mods" / "create" / "src" / "decor.rs").read_text(
            encoding="utf-8"
        )
        material = product.split("fn stone_material(", 1)[1].split(
            "fn full_palette_family(", 1
        )[0]
        authored_targets = {}
        for family, donor, hardness in re.findall(
            r'"([^"]+)"\s*=>\s*\("minecraft:([^"]+)",\s*Some\(([0-9.]+)\),',
            material,
        ):
            if family in FAMILY_DONORS:
                self.assertNotIn(family, authored_targets)
                authored_targets[family] = (donor, float(hardness))
        self.assertEqual(
            authored_targets,
            {family: (donor, RELEASE_HARDNESS) for family, donor in FAMILY_DONORS.items()},
        )

        donor_physics = product.split("const FULL_PALETTE_DONOR_PHYSICS", 1)[1].split(
            "];", 1
        )[0]
        authored = {}
        for donor, blast, tool in re.findall(
            r'\("minecraft:([^"]+)",\s*([0-9.]+),\s*(true|false)\)', donor_physics
        ):
            self.assertNotIn(donor, authored)
            authored[donor] = (float(blast), tool == "true")
        observed = {
            name: (facts["blast_resistance"], facts["tool_required"])
            for name, facts in evidence.items()
        }
        self.maxDiff = 8000
        self.assertEqual(
            authored, observed,
            f"pinned blocks.json blob={blob}; full palette target hardness={RELEASE_HARDNESS}; "
            f"actual donor facts={json.dumps(evidence, sort_keys=True)}",
        )


if __name__ == "__main__":
    unittest.main()
