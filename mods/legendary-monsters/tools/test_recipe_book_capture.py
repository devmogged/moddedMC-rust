"""Controls for the recipe-book packet-fence reader; not a substitute for a live receipt."""
import importlib.util
from pathlib import Path
import struct
import unittest

MODULE = Path(__file__).with_name("recipe_book_capture.py")
spec = importlib.util.spec_from_file_location("recipe_book_capture", MODULE)
reader = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reader)

REGISTRY = {"version": 777, "clientbound": {"play": {"recipe_book_add": 75, "recipe_book_remove": 76, "system_chat": 19}}}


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

    def test_actual_command_marker_order_and_extra_event_diagnostics(self):
        def marker(name):
            return frame(19, b"synthetic component " + reader.MARKER_PREFIX + name.encode())

        ready, give, take, regive, missing = map(marker, reader.MARKERS)
        valid = ready + ADD + give + REMOVE + take + ADD + regive + missing
        self.assertEqual(reader.verify(valid, REGISTRY, segmented=True), 145)
        with self.assertRaisesRegex(ValueError, r"extra recipe book event.*prelude:add\(count=1,first_id=145"):
            reader.verify(ADD + valid, REGISTRY, segmented=True)
        with self.assertRaisesRegex(ValueError, "did not follow its command marker"):
            reader.verify(ready + ADD + give + REMOVE + ADD + take + regive + missing,
                          REGISTRY, segmented=True)
        with self.assertRaisesRegex(ValueError, "out of order"):
            reader.verify(give + valid, REGISTRY, segmented=True)

    def test_explicit_full_initialization_is_required_and_checked_separately(self):
        def marker(name):
            return frame(19, b"synthetic component " + reader.MARKER_PREFIX + name.encode())

        ready, give, take, regive, missing = map(marker, reader.MARKERS)
        command_window = ready + ADD + give + REMOVE + take + ADD + regive + missing
        # Fake full header + first shaped entry marker + the normalized exact
        # stonecutter entry. These are synthetic receipt bytes, not a codec.
        full_body = bytes([2, 0, 1, 99, 0]) + B[1:-2] + bytes([0, 1])
        full = frame(75, full_body)
        self.assertEqual(reader.verify(full + command_window, REGISTRY,
                                       segmented=True, initialized=True), 145)
        # The historical strict command-only mode still rejects this extra frame.
        with self.assertRaisesRegex(ValueError, "extra recipe book event"):
            reader.verify(full + command_window, REGISTRY, segmented=True)
        for invalid in (
            command_window,  # no full receipt
            full + full + command_window,  # two full receipts
            ADD + command_window,  # incremental is not full
            ready + full + ADD + give + REMOVE + take + ADD + regive + missing,
            frame(75, full_body[:-1] + bytes([0])) + command_window,  # not replace
            frame(75, bytes([1]) + full_body[1:]) + command_window,  # not full count
            frame(75, full_body[:5] + bytes([0, 0, 1])) + command_window,  # missing entry
            frame(75, full_body[:-1] + B[1:-2] + bytes([0, 1])) + command_window,  # duplicated entry
            full + ready + ADD + ADD + give + REMOVE + take + ADD + regive + missing,
        ):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                reader.verify(invalid, REGISTRY, segmented=True, initialized=True)
        with self.assertRaisesRegex(ValueError, "requires the actual command markers"):
            reader.verify(full + command_window, REGISTRY, initialized=True)

    def test_separate_login_fence_requires_only_proven_grant_in_either_order(self):
        def marker(name):
            return frame(19, b"synthetic component " + reader.MARKER_PREFIX + name.encode())

        ready, give, take, regive, missing = map(marker, reader.MARKERS)
        command = ready + ADD + give + REMOVE + take + ADD + regive + missing
        grant_body = bytes([1, 0xe4, 0x01, 1, 8, 7, 2, 0])
        grant = frame(75, grant_body)
        full_body = (bytes([3, 0, 1, 99, 0]) + grant_body[1:-2] + bytes([0])
                     + B[1:-2] + bytes([0, 1]))
        full = frame(75, full_body)
        for startup in (full + grant, grant + full):
            self.assertEqual(reader.verify_windows(startup, command, REGISTRY), 145)
        for startup in (
            full,  # readiness must include the actual grant
            grant,  # not a full replacement
            full + grant + grant,
            full + full,
            full + ADD,
            full + REMOVE,
            frame(75, full_body[:5] + B[1:-2] + bytes([0, 1])) + grant,
            frame(75, full_body[:5] + grant_body[1:-2] + bytes([0, 1])) + grant,
            full + grant + ready,  # command marker belongs to the second fence
        ):
            with self.subTest(startup=startup), self.assertRaises(ValueError):
                reader.verify_windows(startup, command, REGISTRY)
        for wrong_command in (
            grant + command, full + command,
            ready + grant + ADD + give + REMOVE + take + ADD + regive + missing,
            command + grant,
        ):
            with self.subTest(command=wrong_command), self.assertRaises(ValueError):
                reader.verify_windows(full + grant, wrong_command, REGISTRY)

    def test_exact_startup_display_matches_each_supported_packet_registry(self):
        current = {"version": 778, "clientbound": {"play": {
            "recipe_book_add": 76, "recipe_book_remove": 77, "system_chat": 125}}}

        def windows(registry, display):
            ids = registry["clientbound"]["play"]
            add = frame(ids["recipe_book_add"], B)
            remove = frame(ids["recipe_book_remove"], bytes([1, 0x91, 0x01]))

            def marker(name):
                return frame(ids["system_chat"], b"synthetic component " +
                             reader.MARKER_PREFIX + name.encode())

            ready, give, take, regive, missing = map(marker, reader.MARKERS)
            command = ready + add + give + remove + take + add + regive + missing
            grant_body = bytes([1, (display & 0x7f) | 0x80, display >> 7,
                                1, 8, 7, 2, 0])
            grant = frame(ids["recipe_book_add"], grant_body)
            full_body = (bytes([3, 0, 1, 99, 0]) + grant_body[1:-2] + bytes([0])
                         + B[1:-2] + bytes([0, 1]))
            full = frame(ids["recipe_book_add"], full_body)
            return full, grant, command

        for registry, exact, other in ((REGISTRY, 228, 233), (current, 233, 228)):
            with self.subTest(version=registry["version"]):
                full, grant, command = windows(registry, exact)
                self.assertEqual(reader.verify(command, registry, segmented=True), 145)
                for startup in (full + grant, grant + full):
                    self.assertEqual(reader.verify_windows(startup, command, registry), 145)
                wrong_full, wrong_grant, wrong_command = windows(registry, other)
                with self.assertRaisesRegex(ValueError, "unexpected startup recipe grant"):
                    reader.verify_windows(wrong_full + wrong_grant, wrong_command, registry)

    def test_explicit_current_scenarios_keep_historical_steps(self):
        root = MODULE.parents[3]
        header = "# Explicit Java 26.4.1 fixture (packet-registry version 778, engine 86539027); select only with matching host/bot." + "\n"
        for name in ("stonecutting-book-packets", "mixed-recipe-book-placement"):
            historical = (root / "tests/scenarios" /
                          f"legendary-monsters-{name}.txt").read_text(encoding="utf-8")
            current = (root / "tests/fixtures/legendary-recipe-book-26.4.1" /
                       f"{name}.txt").read_text(encoding="utf-8")
            with self.subTest(scenario=name):
                self.assertTrue(current.startswith(header))
                self.assertEqual(historical.count("display 228 type 1"), 1)
                self.assertEqual(current.count("display 233 type 1"), 1)
                body = current[len(header):].replace(
                    "display 233 type 1", "display 228 type 1")
                body = body.replace("exact 26.4.1 display 233", "exact 26.3 display 228")
                self.assertEqual(body, historical)

    def test_requires_matching_registry(self):
        for version in (776, 779, None, "778"):
            with self.subTest(version=version), self.assertRaisesRegex(
                    ValueError, "supports only packet-registry versions"):
                reader.verify(ADD + REMOVE + ADD, dict(REGISTRY, version=version))


if __name__ == "__main__":
    unittest.main()
