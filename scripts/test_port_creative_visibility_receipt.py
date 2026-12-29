"""Synthetic bounded stack and paired receipt tests; no game or original assets."""
import tempfile
import unittest
import zipfile
from pathlib import Path

from creative_visibility_receipt import (
    CATALOG,
    EXPECTED_NEW,
    EXPECTED_OLD,
    HIDDEN,
    ITEM_MODELS,
    decode,
    verify_pair,
)


def vint(value):
    result = bytearray()
    while value >= 128:
        result.append((value & 127) | 128)
        value >>= 7
    result.append(value)
    return bytes(result)


def frame(value):
    return vint(len(value)) + value


def stack(model, variant=False, *, extra=b""):
    model = vint(10) + frame(frame(model.encode()))
    data = vint(0) + frame(b"\x0a\x00") if variant else b""
    return b"\x01\x01" + vint(1 + variant + bool(extra)) + b"\x00" + model + data + extra


def catalog(entries):
    return vint(len(entries)) + b"".join(frame(entry) for entry in entries)


def pack(path, entries, *, missing=None, changed=None):
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr(CATALOG, catalog(entries))
        for item in ITEM_MODELS:
            if item == missing:
                continue
            namespace, name = item.split(":", 1)
            archive.writestr(
                f"assets/{namespace}/items/{name}.json",
                b'{"fixture":"changed"}' if item == changed else b'{"fixture":true}',
            )


class CreativeVisibilityReceiptTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.old = Path(self.temp.name) / "old.zip"
        self.new = Path(self.temp.name) / "new.zip"
        self.old_entries = [stack(*entry) for entry in EXPECTED_OLD]
        self.new_entries = [stack(*entry) for entry in EXPECTED_NEW]
        pack(self.old, self.old_entries)

    def test_preserves_exact_visible_stack_bytes_and_all_model_files(self):
        pack(self.new, self.new_entries)
        verify_pair(self.old, self.new)

    def test_leaks_empty_catalog_and_reordered_entries_do_not_pass(self):
        hidden = next(item for item in HIDDEN if item.startswith("abi_"))
        for entries in [
            self.new_entries + [stack(hidden)],
            [],
            self.new_entries[:-1],
            self.new_entries[::-1],
        ]:
            with self.subTest(entries=len(entries)):
                pack(self.new, entries)
                with self.assertRaises(ValueError):
                    verify_pair(self.old, self.new)

    def test_changed_visible_payload_or_hidden_model_cannot_be_discarded(self):
        changed = list(self.new_entries)
        # Change a surviving opaque component but keep identical model and variant.
        changed[0] = stack(EXPECTED_NEW[0][0], extra=vint(6) + frame(b"x"))
        pack(self.new, changed)
        with self.assertRaisesRegex(ValueError, "surviving"):
            verify_pair(self.old, self.new)
        hidden = next(iter(HIDDEN))
        pack(self.new, self.new_entries, missing=hidden)
        with self.assertRaises(KeyError):
            verify_pair(self.old, self.new)
        pack(self.new, self.new_entries, changed=hidden)
        with self.assertRaisesRegex(ValueError, "model bytes"):
            verify_pair(self.old, self.new)

    def test_rejects_truncated_duplicate_and_noncanonical_frames(self):
        model = EXPECTED_NEW[0][0]
        duplicate = stack(model, extra=vint(10) + frame(frame(model.encode())))
        for data in [
            catalog([duplicate]),
            catalog([stack(model)])[:-1],
            catalog([stack(model)]) + b"x",
            b"\x81\x00" + frame(stack(model)),
        ]:
            with self.subTest(data=data):
                with self.assertRaises(ValueError):
                    decode(data)


if __name__ == "__main__":
    unittest.main()
