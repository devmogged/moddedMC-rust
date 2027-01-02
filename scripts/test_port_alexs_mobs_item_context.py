"""Checks item-context selection against tiny synthetic inputs; no original media required."""

import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from port_item_context import HAND_CONTEXTS, hand_or_sprite

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("am_context_stager", HERE / "stage-alexs-mobs-assets.py")
stager = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stager)


class ContextTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.java = self.root / stager.ITEM_RENDERER_PATH
        self.java.parent.mkdir(parents=True)
        self.java.write_bytes(b"class SyntheticItemRenderer {}\n")
        self.assets = {
            "falconry_glove": b'{"parent":"builtin/entity"}',
            "falconry_glove_hand": b'{"parent":"minecraft:item/handheld","textures":{"layer0":"minecraft:item/stick"}}',
            "falconry_glove_inventory": b'{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/feather"}}',
        }
        self.raw = self.archive()
        self.rules = patch.multiple(
            stager,
            ITEM_RENDERER_SHA=stager.git_blob_id(self.java.read_bytes()),
            REVIEWED_ITEM_ARCHIVE_SHA256=hashlib.sha256(self.raw).hexdigest(),
            CONTEXT_MODEL_BLOBS={"falconry_glove": tuple(stager.git_blob_id(x) for x in self.assets.values())},
        )

    def stage_board(self, *, drift=False, overlay=True, duplicate=False):
        receipts = []
        for rel, _ in stager.BOARD_JAVA:
            path = self.root / stager.ITEM_RENDERER_PATH.parents[2] / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"class Source {}\n")
            receipts.append((rel, stager.git_blob_id(path.read_bytes())))
        board = json.dumps({"parent": "item/generated", "textures": {
            "layer0": "alexsmobs:item/straddleboard",
            "layer1": "alexsmobs:item/straddleboard_overlay",
        }}).encode()
        key = stager.PREFIX + "moddedmc/item_definitions/straddleboard.json"
        data = io.BytesIO()
        with ZipFile(data, "w") as jar:
            jar.writestr(stager.PREFIX + "models/item/straddleboard.json", board)
            jar.writestr(stager.PREFIX + "textures/item/straddleboard.png", b"sprite")
            if overlay:
                jar.writestr(stager.PREFIX + "textures/item/straddleboard_overlay.png", b"overlay")
        with patch.multiple(stager, BOARD_JAVA=receipts,
                            BOARD_MODEL=stager.git_blob_id(board + (b" " if drift else b""))), \
                ZipFile(data) as jar, ZipFile(io.BytesIO(), "w") as output:
            if duplicate:
                output.writestr(key, b"{}")
            stager.stage_board(jar, output, self.root)
            return json.loads(output.read(key))["model"]

    def test_straddleboard_only_dyes_the_overlay(self):
        self.assertEqual(self.stage_board(), {
            "type": "minecraft:model", "model": "alexsmobs:item/straddleboard",
            "tints": [{"type": "minecraft:constant", "value": -1},
                      {"type": "minecraft:dye", "default": -5389353}],
        })

    def test_straddleboard_requires_reviewed_model_overlay_and_unique_entry(self):
        for options, message in (({"drift": True}, "wrong reviewed"),
                                 ({"overlay": False}, "missing item model"),
                                 ({"duplicate": True}, "duplicate reviewed")):
            with self.subTest(**options), self.assertRaisesRegex(ValueError, message):
                self.stage_board(**options)

    def archive(self, other=b"x", extra=()):
        buf = io.BytesIO()
        with ZipFile(buf, "w") as z:
            # Fixed metadata makes the complete archive receipt stable across test fixtures.
            from zipfile import ZipInfo
            for name, data in self.assets.items():
                z.writestr(ZipInfo(stager.PREFIX + f"models/item/{name}.json"), data)
            z.writestr(ZipInfo("synthetic/irrelevant"), other)
            for path, data in extra:
                z.writestr(ZipInfo(path), data)
        return buf.getvalue()

    def stage(self, raw=None):
        self.output = io.BytesIO()
        with ZipFile(io.BytesIO(self.raw if raw is None else raw)) as src, ZipFile(self.output, "w") as out:
            stager.stage_context_models(src, out, self.root)

    def test_exact_contexts_and_no_unrelated_item(self):
        with self.rules:
            self.stage()
        with ZipFile(self.output) as out:
            base = stager.PREFIX + "moddedmc/item_definitions/falconry_glove"
            self.assertEqual(out.namelist(), [base + ".json", base + "_hand.json"])
            self.assertEqual(json.loads(out.read(base + "_hand.json")), {
                "model": {"type": "minecraft:model", "model": "alexsmobs:item/falconry_glove_hand"},
            })
            d = json.loads(out.read(out.namelist()[0]))["model"]
            self.assertEqual(d["property"], "minecraft:display_context")
            for ctx in ("none", "gui", "ground", "fixed", "head", "on_shelf", *HAND_CONTEXTS):
                hits = [case["model"]["model"] for case in d["cases"] if ctx in case["when"]]
                model = hits[0] if hits else d["fallback"]["model"]
                self.assertEqual(model, "alexsmobs:item/falconry_glove_" + ("hand" if ctx in HAND_CONTEXTS else "inventory"))

    def test_replaced_archive_with_identical_selected_models_is_not_a_release(self):
        with self.rules, self.assertRaisesRegex(ValueError, "wrong release archive"):
            self.stage(self.archive(other=b"y"))
        with ZipFile(self.output) as out:
            self.assertFalse(out.namelist())

    def test_renderer_drift_is_not_accepted(self):
        self.java.write_bytes(b"class Other {}\n")
        with self.rules, self.assertRaisesRegex(ValueError, "wrong release source"):
            self.stage()

    def test_each_supplied_model_must_match_also(self):
        for key in self.assets:
            with self.subTest(key=key):
                data = self.assets[key]
                self.assets[key] = data + b" "
                mutated = self.archive()
                self.assets[key] = data
                with self.rules, patch.object(stager, "REVIEWED_ITEM_ARCHIVE_SHA256", hashlib.sha256(mutated).hexdigest()):
                    with self.assertRaisesRegex(ValueError, "wrong reviewed item model"):
                        self.stage(mutated)
                with ZipFile(self.output) as out:
                    self.assertFalse(out.namelist())

    def test_unstaged_parent_and_deep_texture_are_rejected(self):
        self.assets["falconry_glove_hand"] = b'{"parent":"alexsmobs:item/glove_base"}'
        base = (stager.PREFIX + "models/item/glove_base.json",
                b'{"textures":{"layer0":"alexsmobs:item/stitch"}}')
        png = (stager.PREFIX + "textures/item/stitch.png", b"synthetic sprite data")
        receipts = {"falconry_glove": tuple(stager.git_blob_id(x) for x in self.assets.values())}
        for extras, missing in [((), "glove_base.json"), ((base,), "stitch.png"), ((base, png), None)]:
            data = self.archive(extra=extras)
            with self.subTest(missing=missing), self.rules, patch.multiple(
                stager, REVIEWED_ITEM_ARCHIVE_SHA256=hashlib.sha256(data).hexdigest(),
                CONTEXT_MODEL_BLOBS=receipts,
            ):
                if missing:
                    with self.assertRaisesRegex(ValueError, "missing item model dependency: .*" + missing):
                        self.stage(data)
                    with ZipFile(self.output) as out:
                        self.assertFalse(out.namelist())
                else:
                    self.stage(data)

    def test_existing_authored_definition_is_never_replaced(self):
        data = self.archive(extra=[(stager.PREFIX + "moddedmc/item_definitions/falconry_glove.json", b"{}")])
        with self.rules, patch.object(stager, "REVIEWED_ITEM_ARCHIVE_SHA256", hashlib.sha256(data).hexdigest()):
            with self.assertRaisesRegex(ValueError, "duplicate reviewed item definition"):
                self.stage(data)

    def test_authored_hand_definition_cannot_be_shadowed(self):
        path = stager.PREFIX + "moddedmc/item_definitions/falconry_glove_hand.json"
        data = self.archive(extra=[(path, b"{}")])
        with self.rules, patch.object(stager, "REVIEWED_ITEM_ARCHIVE_SHA256", hashlib.sha256(data).hexdigest()):
            with self.assertRaisesRegex(ValueError, "duplicate reviewed item definition"):
                self.stage(data)
            with ZipFile(self.output) as out:
                self.assertFalse(out.namelist())

    def test_duplicate_member_rejected_even_when_bytes_agree(self):
        with self.assertWarns(UserWarning):
            data = self.archive(extra=[("synthetic/irrelevant", b"x")])
        with self.rules, patch.object(stager, "REVIEWED_ITEM_ARCHIVE_SHA256", hashlib.sha256(data).hexdigest()):
            with self.assertRaisesRegex(ValueError, "ambiguous release member"):
                self.stage(data)

    def stage_ray(self, drift=None, duplicate=False):
        java = []
        for rel, _ in stager.RAY_JAVA:
            path = self.root / stager.ITEM_RENDERER_PATH.parents[2] / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"class Item {}\n")
            java.append((rel, stager.git_blob_id(path.read_bytes())))
        models = {}
        for name in stager.RAY_MODELS:
            parent = ("alexsmobs:item/stink_ray_hand_base" if name.endswith("_hand")
                      else "minecraft:item/generated")
            data = json.dumps({"parent": parent}).encode()
            self.assets[name] = data
            models[name] = stager.git_blob_id(data)
        if drift:
            self.assets[drift] = b"{}"
        key = stager.PREFIX + "moddedmc/item_definitions/stink_ray"
        data = self.archive(extra=[(key + ".json", b"{}")] if duplicate else [])
        with (ZipFile(io.BytesIO(data)) as src, ZipFile(io.BytesIO(), "w") as out,
              patch.multiple(stager, RAY_JAVA=java, RAY_MODELS=models)):
            stager.stage_stink_ray(src, out, self.root)
            return {suffix: json.loads(out.read(key + suffix + ".json"))["model"]
                    for suffix in ("", "_hand", "_empty_hand")}

    def test_ray_combines_durability_and_context(self):
        models = self.stage_ray()
        root = models[""]
        self.assertEqual(root["type"], "minecraft:range_dispatch")
        self.assertEqual(root["property"], "minecraft:damage")
        self.assertIs(root["normalize"], False)
        self.assertEqual(root["scale"], 1.0)
        self.assertEqual([r["threshold"] for r in root["entries"]], [4])
        for damage in (0, 3, 4, 5):
            suffix = "_empty" if damage >= 4 else ""
            selector = (root["entries"][0]["model"]
                        if damage >= root["entries"][0]["threshold"] else root["fallback"])
            self.assertEqual(selector["property"], "minecraft:display_context")
            self.assertEqual(selector["cases"][0]["when"], list(HAND_CONTEXTS))
            self.assertEqual(selector["cases"][0]["model"], models[suffix + "_hand"])
            name = "alexsmobs:item/stink_ray" + suffix
            self.assertEqual(models[suffix + "_hand"]["model"], name + "_hand")
            self.assertEqual(selector["fallback"]["model"], name + "_inventory")

    def test_ray_rejects_changed_models_and_pack_collisions(self):
        for model in stager.RAY_MODELS:
            with self.subTest(model=model), self.assertRaisesRegex(ValueError, "wrong reviewed"):
                self.stage_ray(drift=model)
        with self.assertRaisesRegex(ValueError, "duplicate reviewed"):
            self.stage_ray(duplicate=True)

    def test_sword_composes_blocking_only_in_hand(self):
        def model(pose):
            return json.dumps({"display": dict.fromkeys(HAND_CONTEXTS, pose)}).encode()

        self.assets.update({
            "skelewag_sword": model({"translation": [0, 0, 0]}),
            "skelewag_sword_blocking": model({"rotation": [0, 0, 90], "translation": [1, 2, 3]}),
            "skelewag_sword_hand": model({"rotation": [0, 0, 15], "translation": [2, 3, 4]}),
            "skelewag_sword_inventory": b'{"parent":"minecraft:item/generated"}',
        })
        receipts = {name: stager.git_blob_id(self.assets[name]) for name in stager.SWORD_MODELS}
        with (patch.multiple(stager, SWORD_JAVA=(), SWORD_MODELS=receipts),
              ZipFile(io.BytesIO(self.archive())) as src, ZipFile(io.BytesIO(), "w") as out):
            stager.stage_sword(src, out, self.root)

            def read(path):
                return json.loads(out.read(stager.PREFIX + path + ".json"))

            key = "moddedmc/item_definitions/skelewag_sword"
            selector = read(key)["model"]
            self.assertEqual(selector["property"], "minecraft:display_context")
            self.assertEqual(selector["fallback"]["model"], "alexsmobs:item/skelewag_sword_inventory")
            case, = selector["cases"]
            self.assertEqual(case["when"], list(HAND_CONTEXTS))
            condition = case["model"]
            self.assertEqual(condition["property"], "minecraft:using_item")
            self.assertEqual(condition["on_false"], read(key + "_hand")["model"])
            self.assertEqual(condition["on_true"]["model"], "alexsmobs:item/skelewag_sword_raised")
            raised = read("models/item/skelewag_sword_raised")
            self.assertEqual(raised["parent"], "alexsmobs:item/skelewag_sword_hand")
            for ctx in HAND_CONTEXTS:
                left = ctx.endswith("_lefthand")
                self.assertEqual(raised["display"][ctx], {
                    "rotation": [0, 0, 75 if left else 105],
                    "translation": [-2, 0 if left else 4, 7],
                })
            with self.assertRaisesRegex(ValueError, "duplicate reviewed sword asset"):
                stager.stage_sword(src, out, self.root)
            receipts["skelewag_sword_blocking"] = "bad"
            with self.assertRaisesRegex(ValueError, "wrong reviewed item model"):
                stager.stage_sword(src, out, self.root)

    def test_helper_rejects_model_escape_and_alias(self):
        for args in [("n/s", "a", "b"), ("n", "../foo", "b"), ("n", "a", "a")]:
            with self.assertRaises(ValueError):
                hand_or_sprite(*args)


if __name__ == "__main__":
    unittest.main()
