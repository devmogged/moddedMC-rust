"""Keep reviewed block-item range class receipts bound to unshadowed base classes."""

import unittest
from types import SimpleNamespace

import port_item_ranges as ranges
from port_classfile import IndexedReleaseHashes


class ItemRangeClassReceipts(unittest.TestCase):
    def test_numeric_shadow_of_any_selected_class_requires_review(self):
        classes = {
            "demo/Meter.class": "a" * 64,
            "demo/Storage.class": "b" * 64,
        }
        rule = dict(property="demo:charge", classes=classes, key="charge", capacity_index=1, empty=0)
        model = dict(property="demo:charge")
        order = ["charge=0", "charge=1"]
        selection = ("charge", 1, 0, ["demo.Meter", "demo.Storage"])
        native = dict(property="moddedmc:block_entity_fraction", scale=1,
                      key="charge", capacity_index=1, empty=0)
        for shadow, blocked in (
                (None, False),
                ("META-INF/versions/21/other/Meter.class", False),
                ("META-INF/versions/non_numeric/demo/Meter.class", False),
                ("META-INF/versions/21/demo/Meter.class", True),
                ("META-INF/versions/21/demo/Storage.class", True)):
            with self.subTest(shadow=shadow):
                hashes = IndexedReleaseHashes({("class", path): sha for path, sha in classes.items()})
                if shadow is not None:
                    hashes["class", shadow] = "c" * 64
                release = SimpleNamespace(hashes=hashes)
                if blocked:
                    with self.assertRaisesRegex(ValueError, "version-specific item property class"):
                        ranges.binding(rule, release)
                    with self.assertRaisesRegex(ValueError, "version-specific item property class"):
                        ranges.suggest(selection, release, model, order)
                else:
                    self.assertEqual(ranges.binding(rule, release), native)
                    self.assertEqual(ranges.suggest(selection, release, model, order),
                                     dict(states=order, item_range=rule))

    def test_existing_missing_or_changed_receipt_refuses(self):
        path = "demo/Meter.class"
        rule = dict(property="demo:charge", classes={path: "a" * 64},
                    key="charge", capacity_index=1, empty=0)
        for hashes in ({}, {("class", path): "b" * 64}):
            with self.subTest(hashes=hashes), self.assertRaisesRegex(ValueError, "changed or missing"):
                ranges.binding(rule, SimpleNamespace(hashes=IndexedReleaseHashes(hashes)))
