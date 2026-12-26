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
            self.assertEqual(out.namelist(), [stager.PREFIX + "moddedmc/item_definitions/falconry_glove.json"])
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

    def test_duplicate_member_rejected_even_when_bytes_agree(self):
        with self.assertWarns(UserWarning):
            data = self.archive(extra=[("synthetic/irrelevant", b"x")])
        with self.rules, patch.object(stager, "REVIEWED_ITEM_ARCHIVE_SHA256", hashlib.sha256(data).hexdigest()):
            with self.assertRaisesRegex(ValueError, "ambiguous release member"):
                self.stage(data)

    def test_helper_rejects_model_escape_and_alias(self):
        for args in [("n/s", "a", "b"), ("n", "../foo", "b"), ("n", "a", "a")]:
            with self.assertRaises(ValueError):
                hand_or_sprite(*args)


if __name__ == "__main__":
    unittest.main()
