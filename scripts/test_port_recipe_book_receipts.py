"""Controls for raw and runner-stdout mixed-recipe receipt formats."""
import unittest

import recipe_book_receipts as reader


def receipt(display, kind):
    return f"[bot] observed incremental recipe display {display} type {kind}".encode()


STONE = receipt(1475, 3)
CRAFT = receipt(1477, 0)
SMELT = receipt(1476, 2)
VALID_RAW = b"\n".join([STONE, CRAFT, SMELT])


class MixedRecipeReceiptsTest(unittest.TestCase):
    def test_raw_process_lines_not_runner_summaries(self):
        log = b"\r\n".join([
            b"> await 12 [bot] observed incremental recipe display 123 type 3",
            b"  ok: " + receipt(99, 3), STONE,
            b"[bot] did: recipe-book-place", CRAFT, SMELT,
        ])
        self.assertEqual(reader.verify_mixed_selection(log), (1475, 1476, 1477))
        with self.assertRaisesRegex(ValueError, "exactly"):
            reader.verify_mixed_selection(b"\n".join(b"  ok: " + line for line in VALID_RAW.splitlines()))

    def test_runner_stdout_is_explicit_and_accepts_hosted_timestamp_and_color(self):
        log = b"\n".join([
            b"2026-01-01T00:00:00.0000000Z > await 12 " + STONE,
            b"2026-01-01T00:00:00.0000001Z  " + STONE,
            b"2026-01-01T00:00:00.0000002Z \x1b[32;1m  ok: " + STONE + b"\x1b[0m",
            b"  ok: " + CRAFT,
            b"2026-01-01T00:00:00Z   ok: " + SMELT,
        ])
        self.assertEqual(reader.verify_mixed_selection(log, runner_stdout=True), (1475, 1476, 1477))
        with self.assertRaisesRegex(ValueError, "exactly"):
            reader.verify_mixed_selection(VALID_RAW, runner_stdout=True)

    def test_missing_extra_malformed_wrong_order_and_duplicate_ids_fail(self):
        controls = [
            b"", STONE + b"\n" + CRAFT, VALID_RAW + b"\n" + SMELT,
            b"\n".join([STONE, SMELT, CRAFT]),
            b"\n".join([STONE, receipt(1475, 0), SMELT]),
            b"\n".join([STONE, CRAFT, receipt(1478, 2)]),
            b"\n".join([STONE, CRAFT, receipt(1476, 3)]),
            b"\n".join([STONE, CRAFT, receipt(2147483648, 2)]),
            b"\n".join([STONE, CRAFT, reader.PREFIX + b"bad type 2"]),
            VALID_RAW + b"\n" + reader.PREFIX + b"1479 type 2 extra",
        ]
        for raw in controls:
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                reader.verify_mixed_selection(raw)
            with self.subTest(stdout=raw), self.assertRaises(ValueError):
                reader.verify_mixed_selection(
                    b"\n".join(b"  ok: " + line for line in raw.splitlines()),
                    runner_stdout=True)

    def test_oversized_receipt_file(self):
        # Keep the synthetic bound check small while exercising the same path.
        from unittest.mock import patch
        with patch.object(reader, "MAX_LOG_BYTES", 1):
            with self.assertRaisesRegex(ValueError, "exceeds"):
                reader.verify_mixed_selection(VALID_RAW)


if __name__ == "__main__":
    unittest.main()
