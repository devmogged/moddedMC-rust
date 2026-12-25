"""Controls for the recipe-book packet-fence reader; not a substitute for a live receipt."""
import importlib.util
from pathlib import Path
import struct
import unittest

MODULE = Path(__file__).with_name("recipe_book_capture.py")
spec = importlib.util.spec_from_file_location("recipe_book_capture", MODULE)
reader = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reader)

REGISTRY = {"version": 777, "clientbound": {"play": {"recipe_book_add": 75, "recipe_book_remove": 76}}}


def frame(kind, data):
    return struct.pack(">iI", kind, len(data)) + data


# The reader checks the prefix/replace bit and compares the complete payload; it
# does not claim to decode these fixture bytes as the original client's entry.
B = bytes([1, 0x91, 0x01, 3, 4, 0, 3, 0])
ADD = frame(75, B)
REMOVE = frame(76, bytes([1, 0x91, 0x01]))


class BookWindowTests(unittest.TestCase):
    def test_matched_id_ignores_other_packet_types(self):
        self.assertEqual(reader.verify(ADD + frame(19, b"unrelated") + REMOVE + ADD, REGISTRY), 145)

    def test_empty_partial_wrong_order_extra_and_mismatched_windows(self):
        for window in (
            b"", ADD, ADD + ADD + REMOVE, ADD + REMOVE + ADD + ADD,
            (ADD + REMOVE + ADD)[:-1], ADD + frame(76, bytes([1, 15])) + ADD,
            ADD + frame(76, bytes([2, 0x91, 0x01, 5])) + ADD,
            ADD + REMOVE + frame(75, B[:-2] + bytes([1, 0])),
            frame(75, B[:3] + bytes([0]) + B[4:]) + REMOVE + ADD,
            frame(75, B[:-1] + bytes([1])) + REMOVE + ADD,
            frame(75, bytes([1, 0xff, 0xff, 0xff, 0xff, 0x1f, 3, 0])) + REMOVE + ADD,
        ):
            with self.subTest(window=window), self.assertRaises(ValueError):
                reader.verify(window, REGISTRY)

    def test_requires_matching_registry(self):
        with self.assertRaises(ValueError):
            reader.verify(ADD + REMOVE + ADD, dict(REGISTRY, version=778))


if __name__ == "__main__":
    unittest.main()
