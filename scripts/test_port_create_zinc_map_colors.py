"""Check released Create zinc storage/ore map colors on the checked-in engine.

This compares native registry metadata with the released source's exact
map-color declarations. It does not exercise map drawing, loot, or worldgen.
"""

import hashlib
import json
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "pumpkin" / "assets"
LIMIT = 64 * 1024 * 1024
TARGETS = {
    "zinc_ore": ("gold_ore", "metal"),
    "deepslate_zinc_ore": ("deepslate_gold_ore", "stone"),
    "raw_zinc_block": ("raw_gold_block", "glow_lichen"),
    "zinc_block": ("iron_block", "glow_lichen"),
}


def read_registry(name, limit):
    with (ASSETS / name).open("rb") as handle:
        raw = handle.read(limit + 1)
    if len(raw) > limit:
        raise ValueError(f"{name} exceeds the registry evidence bound")
    blob = hashlib.sha1(
        f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
    ).hexdigest()
    return json.loads(raw), blob


class CreateZincMapTests(unittest.TestCase):
    def test_inherited_zinc_map_matches_released_color(self):
        # Released Create AllBlocks selects METAL/STONE/GLOW_LICHEN
        # for these exact four registered paths. Verify the live native
        # registration's physical donors and its single empty state.
        source = (ROOT / "mods" / "create" / "src" / "zinc.rs").read_text(
            encoding="utf-8"
        )
        table = source.split("for (path, name, physical) in [", 1)[1].split(
            "] {", 1
        )[0]
        rows = {}
        for path, donor in re.findall(
            r'\(\s*"([^"]+)"\s*,\s*"[^"]+"\s*,\s*"minecraft:([^"]+)"\s*,?\s*\)',
            table,
        ):
            self.assertNotIn(path, rows)
            rows[path] = donor
        self.assertEqual(rows, {path: row[0] for path, row in TARGETS.items()})
        self.assertEqual(source.count("states: &[State {"), 1)
        self.assertEqual(source.count('properties: "",'), 1)
        self.assertIn("physical,", source)
        self.assertNotIn("set_state_map_color", source)

        colors, colors_blob = read_registry("map_colors.json", 1024 * 1024)
        by_id, by_name = {}, {}
        target_names = {row[1] for row in TARGETS.values()}
        for color in colors:
            self.assertIs(type(color["id"]), int)
            self.assertIn(color["id"], range(256))
            self.assertIs(type(color["name"]), str)
            self.assertNotIn(color["id"], by_id)
            by_id[color["id"]] = color["name"]
            # Only the target names must be unique. Reserved none is aliased.
            if color["name"] in target_names:
                self.assertNotIn(color["name"], by_name)
                by_name[color["name"]] = color["id"]
        self.assertEqual(set(by_name), target_names)

        data, blocks_blob = read_registry("blocks.json", LIMIT)
        donors = {}
        for donor in sorted(set(rows.values())):
            matched = [block for block in data["blocks"] if block["name"] == donor]
            self.assertEqual(len(matched), 1, donor)
            block = matched[0]
            self.assertIs(type(block["map_color"]), int)
            self.assertIn(block["map_color"], by_id, donor)
            donors[donor] = block["map_color"]

        observed, expected, evidence = {}, {}, {}
        for path, (donor, color) in TARGETS.items():
            selector = f"create:{path}"
            expected[selector] = by_name[color]
            observed[selector] = donors[donor]
            evidence[path] = {
                "donor": donor,
                "actual": by_id[donors[donor]],
                "actual_id": donors[donor],
                "released": color,
                "released_id": by_name[color],
            }
        self.assertEqual(len(expected), 4)
        self.maxDiff = 8000
        self.assertEqual(
            observed, expected,
            f"pinned blocks.json={blocks_blob}; map_colors.json={colors_blob}; "
            f"actual inherited zinc facts={json.dumps(evidence, sort_keys=True)}",
        )


if __name__ == "__main__":
    unittest.main()
