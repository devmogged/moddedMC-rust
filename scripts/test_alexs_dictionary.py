import io
import json
import os
from pathlib import Path
import unittest
import warnings
from zipfile import ZipFile

import alexs_dictionary as book


class DictionaryTests(unittest.TestCase):
    def test_java_space_and_utf16_rules(self):
        self.assertEqual(
            list(book.java_words("  one  two  \r\n\r\nthree\n")),
            ["", "", "one", "", "two", "", "three"],
        )
        self.assertEqual(book.utf16_length("a😀b"), 4)
        self.assertEqual(list(book.java_words("")), [])

    def test_title_and_explicit_spacing(self):
        lines, last = book.paginate(
            "<NEWLINE>\n<NEWLINE>\nhello",
            book.spacing([], []),
        )
        self.assertEqual(last, 0)
        self.assertEqual(lines, [
            [0, 10, 22, ""],
            [0, 10, 46, ""],
            [0, 10, 70, " hello"],
        ])

    def test_switch_column_and_spread(self):
        lines, last = book.paginate(" ".join(["<NEWLINE>"] * 15 + ["end"]))
        self.assertEqual(lines[7][:3], [0, 210, 10])
        self.assertEqual(lines[14][:3], [1, 10, 10])
        self.assertEqual(last, 1)

    def test_final_word_overflow_matches_citadel(self):
        lines, _ = book.paginate("a" * 32 + " bb")
        self.assertEqual(lines, [[0, 10, 10, " " + "a" * 32 + " bb"]])

    def test_recipe_spacing_is_downward_and_column_specific(self):
        recipe = {"page": 0, "x": 20, "y": 15, "scale": 1}
        spaces = book.spacing([], [recipe])
        self.assertEqual(spaces[0], (0, 20, 0, 60, True))
        lines, _ = book.paginate("one two three", spaces)
        self.assertEqual(lines[0][2], 82)
        recipe["x"] = 210
        lines, _ = book.paginate("one two three", book.spacing([], [recipe]))
        self.assertEqual(lines[0][2], 34)

    def test_short_translation_keeps_later_recipe(self):
        content = book.page_content(
            "sample", "short", [], [],
            [{"page": 2, "x": 210, "y": 20, "scale": 1.3}], [],
        )
        self.assertEqual(content["last"], 2)

    def test_narrow_recipe_preserves_flat_order(self):
        placement = {
            "recipe": "sample:arrow", "x": 5, "y": 10,
            "scale": 1, "page": 0, "shapeless": False,
        }
        recipe = {
            "type": "minecraft:crafting_shaped",
            "pattern": ["A", "B", "A"],
            "key": {
                "A": {"item": "sample:part"},
                "B": {"tag": "forge:rods/wooden"},
            },
            "result": {"item": "sample:arrow", "count": 6},
        }
        row = book.recipe_data(recipe, placement)
        self.assertEqual(len(row["cells"]), 3)
        self.assertEqual(row["cells"][1]["fallback"], ["minecraft:stick"])
        self.assertEqual(row["result"]["count"], 6)
        recipe["pattern"] = ["A A", " B "]
        row = book.recipe_data(recipe, placement)
        self.assertEqual(len(row["cells"]), 6)
        self.assertIsNone(row["cells"][1])
        self.assertIsNone(row["cells"][3])

    def test_unknown_tag_and_untrusted_entity_data_rejected(self):
        with self.assertRaises(ValueError):
            book.ingredient({"tag": "sample:unknown"})
        entity = {
            "entity": "alexsmobs:anaconda_part",
            "page": 0, "x": 5, "y": 8, "scale": 1,
            "rot_x": 30, "rot_y": 120, "rot_z": 0,
            "follow_cursor": False, "entity_data": "{BodyModel:2}",
        }
        self.assertEqual(
            book.entity_data(entity)["variant"], {"BodyModel": 2},
        )
        entity["entity_data"] = "{BodyModel:2,Other:1}"
        with self.assertRaises(ValueError):
            book.entity_data(entity)

    def test_duplicate_json_and_zip_members_rejected(self):
        with self.assertRaises(ValueError):
            book.decode(b'{"x":1,"x":2}')
        buf = io.BytesIO()
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            with ZipFile(buf, "w") as archive:
                archive.writestr("item", b"a")
                archive.writestr("item", b"b")
        buf.seek(0)
        with ZipFile(buf) as archive:
            with self.assertRaises(ValueError):
                book.members(archive)

    def test_fractional_offset_and_centipede_identifiers(self):
        button = {
            "entity": "alexsmobs:centipede_head",
            "linked_page": "cave_centipede.json",
            "page": 0, "x": 30, "y": 10,
            "scale": 1.2, "entity_scale": 1.5,
            "offset_x": 0.5, "offset_y": -2,
        }
        link = book.link_data(button)
        self.assertEqual(link["icon"], "alexsmobs:spawn_egg_centipede")
        self.assertEqual(link["dx"], 0.5)
        self.assertEqual(link["size"], 28)
        self.assertEqual(link["buttonScale"], 1.2)


@unittest.skipUnless(
    os.getenv("ALEX_BOOK_JAR") and os.getenv("ALEX_BOOK_SOURCE"),
    "requires ignored local release inputs",
)
class LocalReleaseTests(unittest.TestCase):
    def test_complete_release(self):
        links, resources = book.compile_book(
            Path(os.environ["ALEX_BOOK_JAR"]),
            Path(os.environ["ALEX_BOOK_SOURCE"]),
        )
        self.assertEqual(len(resources), 1348)
        self.assertEqual(len(links), 89)
        self.assertNotIn("sea_bear", {link["key"] for link in links})

        def page(key, locale="en_us"):
            return json.loads(resources[f"{book.VISUAL}{locale}/{key}.bin"])

        self.assertGreaterEqual(page("root")["last"], 2)
        self.assertEqual(len(page("root")["items"][0]["cycle"]), 89)
        self.assertEqual(len(page("anaconda")["entities"]), 9)
        self.assertEqual(len(page("bone_serpent")["entities"]), 5)
        self.assertEqual(len(page("cave_centipede")["entities"]), 5)
        self.assertEqual(len(page("void_worm")["entities"]), 7)
        self.assertEqual(len(page("sea_bear")["entities"]), 1)
        eagle = page("bald_eagle")
        self.assertEqual(eagle["last"], 2)
        self.assertEqual(
            [(r["id"], r["page"], r["x"], r["y"], r["scale"]) for r in eagle["recipes"]],
            [
                ("alexsmobs:falconry_glove", 2, 210, 20, 1.3),
                ("alexsmobs:falconry_hood", 2, 210, 110, 1.3),
            ],
        )
        # Citadel keeps the final word on the overflowing line opposite the recipes.
        with ZipFile(os.environ["ALEX_BOOK_JAR"]) as jar:
            source = jar.read(book.BOOK + "en_us/bald_eagle.txt").decode("utf-8-sig")
        paragraph = source.rsplit("<NEWLINE>", 1)[-1].strip()
        rows = [row for row in eagle["lines"] if row[0] == 2]
        self.assertEqual([(x, y) for _, x, y, _ in rows],
                         [(10, 10), (10, 34), (10, 46), (10, 58), (10, 70)])
        self.assertEqual(" ".join(row[3] for row in rows[1:]).strip(), paragraph)
        self.assertEqual(rows[-1][3], " ".join(paragraph.split()[-7:]))
        self.assertEqual(
            page("hammerhead_shark")["recipes"][0]["result"]["count"], 6,
        )
        self.assertEqual(
            page("devils_hole_pupfish", "pl_pl")["key"], "devils_hole_pupfish",
        )
        self.assertNotIn(book.VISUAL + "sv_se/triops.bin", resources)
        self.assertNotIn(book.VISUAL + "vi_vn/caiman.bin", resources)
        self.assertNotIn(book.VISUAL + "pl_pl/skunk.bin", resources)
        for data in resources.values():
            self.assertLessEqual(len(data), book.PAGE_LIMIT)



class PackageTests(unittest.TestCase):
    def test_hidden_models_supply_exactly_one_adult_root(self):
        raw = io.BytesIO()
        with ZipFile(raw, "w") as archive:
            for kind, (variant, _) in book.DEFAULT_POSES.items():
                archive.writestr(book.MODEL_DIR + kind.split(":")[1] + ".json", book.encode({
                    "hidden": ["root", "other_root"],
                    "parts": [{"name": "root"}, {"name": "other_root"}],
                    "variant_textures": {variant: "alexsmobs:textures/entity/test.png"},
                }))
        with ZipFile(raw) as archive:
            poses = book.default_poses(archive, [*book.DEFAULT_POSES, "alexsmobs:moose"])
        self.assertEqual(set(poses), set(book.DEFAULT_POSES))
        self.assertTrue(all(value[0]["part"] == "root" for value in poses.values()))
        self.assertEqual(poses["alexsmobs:leafcutter_ant"], [
            {"part": "root", "variant": "worker", "scale": 32 / 128},
        ])
        self.assertEqual(poses["alexsmobs:flutter"][0]["variant"], "base")
        self.assertEqual(poses["alexsmobs:tarantula_hawk"][0]["scale"], 0.9)

    def test_segment_variants_select_one_released_anchor(self):
        raw = io.BytesIO()
        with ZipFile(raw, "w") as archive:
            for kind, choices in book.SEGMENT_POSES.items():
                names = sorted({row[0] for row in choices})
                archive.writestr(book.MODEL_DIR + kind.split(":")[1] + ".json", book.encode({
                    "hidden": names,
                    "parts": [{"name": name} for name in names],
                    "variant_textures": {choices[0][1]: "alexsmobs:textures/entity/test.png"},
                }))
        with ZipFile(raw) as archive:
            poses = book.default_poses(archive, book.SEGMENT_POSES)
        self.assertEqual([p["part"] for p in poses["alexsmobs:anaconda_part"]],
                         ["body_anchor", "neck_anchor", "body_anchor", "tail_anchor"])
        for name in ("bone_serpent_part", "void_worm_part"):
            self.assertEqual(poses["alexsmobs:" + name],
                             [{"part": "body_anchor", "variant": "body", "scale": 1.0}])

    def test_unavailable_adult_root_is_not_silently_accepted(self):
        raw = io.BytesIO()
        with ZipFile(raw, "w") as archive:
            archive.writestr(book.MODEL_DIR + "flutter.json", book.encode({
                "parts": [{"name": "root"}], "hidden": ["potted_root"],
                "variant_textures": {"base": "alexsmobs:textures/entity/test.png"},
            }))
        with ZipFile(raw) as archive, self.assertRaisesRegex(ValueError, "unavailable default"):
            book.default_poses(archive, ["alexsmobs:flutter"])

    def test_every_descriptor_is_discovered_without_embedding_geometry(self):
        buf = io.BytesIO()
        with ZipFile(buf, "w") as archive:
            archive.writestr("assets/alexsmobs/textures/entity/base.png", b"png")
            for i in range(98):
                archive.writestr(
                    book.MODEL_DIR + f"rig_{i}.json",
                    book.encode({
                        "version": 1,
                        "textures": ["alexsmobs:textures/entity/base.png"],
                        "parts": [{"name": "base"}],
                    }),
                )
        buf.seek(0)
        with ZipFile(buf) as archive:
            models = book.packaged_models(archive, book.members(archive))
        self.assertEqual(set(models), {f"alexsmobs:rig_{i}" for i in range(98)})
        self.assertTrue(all(isinstance(v, str) for v in models))

    def test_descriptor_without_its_texture_is_rejected(self):
        buf = io.BytesIO()
        with ZipFile(buf, "w") as archive:
            archive.writestr(book.MODEL_DIR + "part.json", book.encode({
                "version": 1,
                "textures": ["alexsmobs:textures/entity/missing.png"],
                "parts": [{"name": "part"}],
            }))
        buf.seek(0)
        with ZipFile(buf) as archive:
            with self.assertRaises(ValueError):
                book.packaged_models(archive, book.members(archive))

    @unittest.skipUnless(
        all(os.getenv(k) for k in (
            "ALEX_BOOK_INPUT", "ALEX_BOOK_OUTPUT", "ALEX_BOOK_CITADEL",
            "ALEX_BOOK_JAR", "ALEX_BOOK_SOURCE",
        )),
        "requires both private packages and reviewed release inputs",
    )
    def test_staged_package_roundtrip(self):
        source = book.local_path(os.environ["ALEX_BOOK_INPUT"])
        result = book.local_path(os.environ["ALEX_BOOK_OUTPUT"])
        atlases, art = book.book_art(Path(os.environ["ALEX_BOOK_CITADEL"]))
        links, pages = book.compile_book(
            Path(os.environ["ALEX_BOOK_JAR"]),
            Path(os.environ["ALEX_BOOK_SOURCE"]),
        )
        with ZipFile(source) as before, ZipFile(result) as after:
            old = book.members(before)
            new = book.members(after)
            expected = set(pages) | set(art) | {book.CATALOG, book.MARKER}
            self.assertEqual(new - old, expected)
            self.assertFalse(old - new)
            self.assertEqual(after.read(book.MARKER), b"2")
            self.assertIsNone(after.testzip())
            for name in old:
                self.assertEqual(before.read(name), after.read(name), name)
            for name, raw in {**pages, **art}.items():
                self.assertEqual(after.read(name), raw, name)
            raw = after.read(book.CATALOG)
            self.assertLessEqual(len(raw), 256 * 1024)
            layout = book.decode(raw)["dictionary"]
            self.assertEqual(layout["version"], 2)
            self.assertEqual(layout["atlases"], atlases)
            self.assertEqual(layout["book"]["links"], links)
            models = book.packaged_models(before, old)
            self.assertEqual(layout["book"]["models"], models)
            self.assertEqual(layout["book"]["default_poses"], book.default_poses(before, models))
            self.assertEqual(len(models), int(os.getenv("ALEX_BOOK_MODELS", "98")))
            self.assertEqual(len(pages), 1348)
            self.assertEqual(len(links), 89)
            self.assertEqual(layout["book"]["portraits"], {})
            self.assertEqual(
                book.verify_media(after, Path(os.environ["ALEX_BOOK_JAR"])),
                book.verify_media(before, Path(os.environ["ALEX_BOOK_JAR"])),
            )


if __name__ == "__main__":
    unittest.main()
