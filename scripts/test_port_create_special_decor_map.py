"""Guard the six released special-decor map colors on the current engine.

Only source tables and the exact checked-in engine registry are read. The
result is a native map-color metadata regression, not a map-pixel test.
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
    "brass_block": ("iron_block", "terracotta_yellow", "BLOCKS"),
    "industrial_iron_block": ("iron_block", "color_gray", "BLOCKS"),
    "weathered_iron_block": ("iron_block", "color_gray", "BLOCKS"),
    "rose_quartz_block": ("amethyst_block", "terracotta_pink", "PILLARS"),
    "rose_quartz_tiles": ("deepslate", "terracotta_pink", "BLOCKS"),
    "small_rose_quartz_tiles": ("deepslate", "terracotta_pink", "BLOCKS"),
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


class CreateSpecialDecorMapTests(unittest.TestCase):
    def test_special_decor_overrides_match_released_map_colors(self):
        # The released AllBlocks and BuilderTransformers explicitly select
        # these six colors outside the seven full-palette stone families.
        # Current decor registration uses the following physical donors.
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
        for path, (donor, _, table) in TARGETS.items():
            self.assertEqual(rows[path], (donor, table), path)

        colors, colors_blob = read_registry("map_colors.json", 1024 * 1024)
        by_id = {}
        by_name = {}
        target_names = {row[1] for row in TARGETS.values()}
        for color in colors:
            self.assertIs(type(color["id"]), int)
            self.assertIn(color["id"], range(256))
            self.assertIs(type(color["name"]), str)
            self.assertNotIn(color["id"], by_id)
            by_id[color["id"]] = color["name"]
            # Reserved IDs 62/63 share the name "none" with ID 0. Names
            # must be unique for our three target colors, not unrelated IDs.
            if color["name"] in target_names:
                self.assertNotIn(color["name"], by_name)
                by_name[color["name"]] = color["id"]
        self.assertEqual(set(by_name), target_names)

        data, blocks_blob = read_registry("blocks.json", LIMIT)
        donors = {}
        for donor in sorted({row[0] for row in TARGETS.values()}):
            matched = [block for block in data["blocks"] if block["name"] == donor]
            self.assertEqual(len(matched), 1, donor)
            block = matched[0]
            self.assertIs(type(block["map_color"]), int)
            self.assertIn(block["map_color"], by_id, donor)
            donors[donor] = block["map_color"]

        # The first raw-schema check (9401260b, job 161693808762) exposed
        # the reserved "none" aliases. With that corrected, c2dc73fc/job
        # 161695958051 proved a real inherited-color mismatch for all six
        # blocks on this registry. Keep both immutable receipts. The native
        # map now uses the authored explicit state-color table rather than
        # the inherited donor map_color for these eight exact selectors.
        product = (ROOT / "mods" / "create" / "src" / "decor.rs").read_text(
            encoding="utf-8"
        )
        policy = product.split("const SPECIAL_DECOR_MAP_COLORS", 1)[1].split(
            "];", 1
        )[0]
        authored = {}
        for path, color in re.findall(r'\("([^"]+)",\s*"([^"]+)"\)', policy):
            self.assertNotIn(path, authored)
            authored[path] = color
        self.assertEqual(authored, {path: row[1] for path, row in TARGETS.items()})

        observed, expected = {}, {}
        evidence = {}
        for path, (donor, color, table) in TARGETS.items():
            properties = ["axis=x", "axis=y", "axis=z"] if table == "PILLARS" else [""]
            self.assertIn(color, by_name)
            for property in properties:
                selector = f"create:{path}[{property}]" if property else f"create:{path}"
                self.assertNotIn(selector, expected)
                expected[selector] = by_name[color]
                observed[selector] = by_name[authored[path]]
            evidence[path] = {
                "donor": donor,
                "actual": by_id[donors[donor]],
                "actual_id": donors[donor],
                "released": color,
                "released_id": by_name[color],
            }
        self.assertEqual(len(expected), 8)
        self.maxDiff = 8000
        self.assertEqual(
            observed, expected,
            f"pinned blocks.json={blocks_blob}; map_colors.json={colors_blob}; "
            f"actual donor and released special-decor facts={json.dumps(evidence, sort_keys=True)}",
        )


if __name__ == "__main__":
    unittest.main()
