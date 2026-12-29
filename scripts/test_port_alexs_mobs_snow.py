"""Synthetic framebuffer probes. No game assets or accepted goldens required."""
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
import zlib

import check_alex_moose_snow as check


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def screenshot(calf, state, dx=0):
    # Half-size fixed camera. Background includes sky and gray stone.
    width, height = 640, 360
    rows = [bytearray((175, 201, 255) if y < 141 else (130, 130, 131)) * width for y in range(height)]
    if calf:
        faces = [(291, 152, 323, 176, 15), (323, 147, 344, 177, 18)]
    else:
        faces = [(264, 126, 334, 179, 15), (334, 115, 380, 179, 18)]
    for left, top, right, bottom, texels in faces:
        for y in range(top, bottom):
            v = (y + 0.5 - top) * texels / (bottom - top)
            for x in range(left + dx, right + dx):
                color = (44, 39, 31) if (x // 4 + y // 3) % 2 else (30, 23, 19)
                if state == "blank":
                    continue
                if state == "whiteout":
                    color = (210, 210, 210)
                if state in ("snow", "gray") and (v < 4 or v < 9 and x % 5 < 2):
                    color = (163, 187, 188) if x % 2 and state == "snow" else (197, 197, 197)
                rows[y][3 * x:3 * x + 3] = bytes(color)
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    data = zlib.compress(b"".join(b"\0" + row for row in rows))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", data)
            + chunk(b"IEND", b""))


class MooseSnow(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.adult = self.root / "adult/client/screenshots"
        self.calf = self.root / "calf/client/screenshots"
        for folder, prefix, initial in ((self.adult, "moose-", "antlered"), (self.calf, "moose-calf-", "dry")):
            folder.mkdir(parents=True)
            for suffix in (initial, "snow", "snow-restart", "shoveled"):
                state = "snow" if suffix.startswith("snow") else "dry"
                (folder / f"{prefix}{suffix}.png").write_bytes(screenshot(folder == self.calf, state))

    def test_visible_coat_both_ages_before_and_after_restart(self):
        self.assertEqual(len(check.verify(self.root)), 4)

    def test_invisible_overlay_even_when_other_age_has_snow(self):
        for suffix in ("snow", "snow-restart"):
            (self.calf / f"moose-calf-{suffix}.png").write_bytes(screenshot(True, "dry"))
        with self.assertRaisesRegex(ValueError, r"moose-calf-snow\.png.*0\.0%") as caught:
            check.verify(self.root)
        self.assertIn("moose-calf-snow-restart.png", str(caught.exception))

    def test_restart_independently_requires_snow(self):
        (self.adult / "moose-snow-restart.png").write_bytes(screenshot(False, "dry"))
        with self.assertRaisesRegex(ValueError, "FAIL moose-snow-restart.png"):
            check.verify(self.root)

    def test_changed_pixels_alone_do_not_show_a_coat(self):
        path = self.adult / "moose-snow.png"
        for state, dx in (("dry", 26), ("blank", 0), ("whiteout", 0), ("gray", 0), ("snow", 32)):
            with self.subTest(state=state, dx=dx):
                path.write_bytes(screenshot(False, state, dx))
                with self.assertRaisesRegex(ValueError, "FAIL moose-snow.png"):
                    check.verify(self.root)

    def test_controls_must_show_uncoated_fur(self):
        for name, state in (("moose-calf-dry.png", "blank"), ("moose-calf-shoveled.png", "snow")):
            path = self.calf / name
            with self.subTest(name=name):
                path.write_bytes(screenshot(True, state))
                with self.assertRaisesRegex(ValueError, "dry and shoveled fur"):
                    check.verify(self.root)
                path.write_bytes(screenshot(True, "dry"))

    def test_missing_duplicate_and_mixed_runs_are_not_evidence(self):
        path = self.adult / "moose-antlered.png"
        other = self.root / path.name
        other.write_bytes(path.read_bytes())
        with self.assertRaisesRegex(ValueError, "moose-antlered.png, found 2"):
            check.verify(self.root)
        path.unlink()
        with self.assertRaisesRegex(ValueError, "one run per subject"):
            check.verify(self.root)
        other.unlink()
        with self.assertRaisesRegex(ValueError, "moose-antlered.png, found 0"):
            check.verify(self.root)

    def test_truncated_frame(self):
        path = self.calf / "moose-calf-snow.png"
        path.write_bytes(path.read_bytes()[:-8])
        with self.assertRaisesRegex(ValueError, "moose-calf-snow.png truncated PNG"):
            check.verify(self.root)

    def test_rgba_scanline_filters(self):
        # Two pixels per row, increasing each channel by 10 between rows.
        scanlines = bytes([
            0, 10, 20, 30, 255, 20, 30, 40, 255,
            1, 20, 30, 40, 255, 10, 10, 10, 0,
            2, 10, 10, 10, 0, 10, 10, 10, 0,
            3, 25, 30, 35, 128, 10, 10, 10, 0,
            4, 10, 10, 10, 0, 10, 10, 10, 0,
        ])
        for i, row in enumerate(check.unfilter(scanlines, 9, 4), 1):
            a = 10 * i
            self.assertEqual(row, bytes([a, a + 10, a + 20, 255, a + 10, a + 20, a + 30, 255]))


if __name__ == "__main__":
    unittest.main()
