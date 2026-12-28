"""Check the four core Create casing map colors on the pinned native registry.

Only authored registration and checked-in registry metadata are read. Shadow
and Radiant Casing already have separate explicit catalog colors; this oracle
does not cover them, material physics, or actual drawn maps.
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
    "CASING": ("create:andesite_casing", "andesite", "podzol"),
    "BRASS_CASING": ("create:brass_casing", "andesite", "terracotta_brown"),
    "COPPER_CASING": ("create:copper_casing", "copper_block", "terracotta_light_gray"),
    "RAILWAY_CASING": ("create:railway_casing", "andesite", "terracotta_cyan"),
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


class CreateCoreCasingMapTests(unittest.TestCase):
    def test_registered_core_casing_map_matches_released_color(self):
        # Released Create AllBlocks explicitly overrides all four colors.
        # Verify the exact registrations, including their actual physical
        # templates and empty-state helper, instead of assuming all casings
        # inherit the same donor.
        source = (ROOT / "mods" / "create" / "src" / "lib.rs").read_text(
            encoding="utf-8"
        )
        constants = dict(re.findall(
            r'^const (CASING|BRASS_CASING|COPPER_CASING|RAILWAY_CASING|STONE): '
            r'&str = "([^"]+)";$',
            source, re.MULTILINE,
        ))
        self.assertEqual(set(constants), set(TARGETS) | {"STONE"})
        self.assertEqual(constants["STONE"], "minecraft:andesite")
        register = source.split("fn register_casings(", 1)[1].split(
            "fn relay_shape(", 1
        )[0]
        self.assertIn(
            'let single = |model: &str| vec![(String::new(), model.to_owned(), 0, 0, 1)];',
            register,
        )
        self.assertIn("content.add_block(", register)
        self.assertEqual(register.count("content.set_state_map_color("), 4)
        rows = {}
        for symbol, physical, setter, color in re.findall(
            r'\badd\(\s*registry,\s*(CASING|COPPER_CASING|BRASS_CASING|RAILWAY_CASING)'
            r'\s*,\s*"[^"]+"\s*,\s*""\s*,\s*"[^"]*"\s*,\s*&single\("[^"]+"\)'
            r'\s*,\s*&\[\]\s*,\s*(STONE|"minecraft:[^"]+")\s*,?\s*\)\?;'
            r'\s+content\.set_state_map_color\(registry,\s*(\w+)\s*,\s*"([^"]+)"\)\?;',
            register,
        ):
            self.assertNotIn(symbol, rows)
            self.assertEqual(setter, symbol)
            donor = constants["STONE"] if physical == "STONE" else physical.strip('"')
            self.assertTrue(donor.startswith("minecraft:"))
            rows[symbol] = (constants[symbol], donor.removeprefix("minecraft:"), color)
        self.assertEqual(rows, TARGETS)

        colors, colors_blob = read_registry("map_colors.json", 1024 * 1024)
        by_id, by_name = {}, {}
        target_names = {row[2] for row in TARGETS.values()}
        for color in colors:
            self.assertIs(type(color["id"]), int)
            self.assertIn(color["id"], range(256))
            self.assertIs(type(color["name"]), str)
            self.assertNotIn(color["id"], by_id)
            by_id[color["id"]] = color["name"]
            if color["name"] in target_names:
                self.assertNotIn(color["name"], by_name)
                by_name[color["name"]] = color["id"]
        self.assertEqual(set(by_name), target_names)

        data, blocks_blob = read_registry("blocks.json", LIMIT)
        donors = {}
        for donor in sorted({row[1] for row in TARGETS.values()}):
            matched = [block for block in data["blocks"] if block["name"] == donor]
            self.assertEqual(len(matched), 1, donor)
            block = matched[0]
            self.assertIs(type(block["map_color"]), int)
            self.assertIn(block["map_color"], by_id, donor)
            donors[donor] = block["map_color"]

        observed, expected, evidence = {}, {}, {}
        for symbol, (selector, donor, color) in TARGETS.items():
            expected[selector] = by_name[color]
            observed[selector] = by_name[rows[symbol][2]]
            evidence[selector] = {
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
            f"actual inherited core casing facts={json.dumps(evidence, sort_keys=True)}",
        )


if __name__ == "__main__":
    unittest.main()
