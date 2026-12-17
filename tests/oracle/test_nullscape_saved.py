"""Offline tests for the 26.3 End comparator; no pack or Java server needed."""
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
import zlib

import nullscape_saved as saved


def sections(block="minecraft:air", biome="minecraft:the_end"):
    return [{"Y": y, "block_states": {"palette": [block]}, "biomes": {"palette": [biome]}}
            for y in range(24)]


def terrain(x=-1, z=0, *, version=5023, status=b"minecraft:full"):
    def field(tag, name, value):
        return struct.pack(">BH", tag, len(name)) + name + value

    return (b"\x0a\0\0" + field(3, b"xPos", struct.pack(">i", x))
            + field(3, b"zPos", struct.pack(">i", z))
            + field(3, b"DataVersion", struct.pack(">i", version))
            + field(8, b"Status", struct.pack(">H", len(status)) + status) + b"\0")


def region(data):
    header = bytearray(8192)
    struct.pack_into(">I", header, 31 * 4, 2 * 256 + 1)
    body = b"\2" + zlib.compress(data)
    return header + (struct.pack(">I", len(body)) + body).ljust(4096, b"\0")


class SavedTerrain(unittest.TestCase):
    def test_signed_region_coordinates_damage_and_status(self):
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            file = folder / "r.-1.0.mca"
            valid = region(terrain())
            file.write_bytes(valid)
            self.assertEqual(saved.chunk(folder, -1, 0)["xPos"], -1)
            for malformed in (valid[:8195], region(terrain(0)), region(terrain(version=5000)),
                              region(terrain(status=b"minecraft:spawn")), region(terrain() + b"x"),
                              region(b"\x0a\0\0" + b"\x03\0\x01x\0\0\0\1" * 2 + b"\0")):
                file.write_bytes(malformed)
                with self.assertRaises(ValueError):
                    saved.chunk(folder, -1, 0)

    def test_384_height_bounds_and_light_only_boundary(self):
        parts = sections()
        self.assertEqual(len(saved.sections({"sections": [{"Y": -1, "SkyLight": b""}, *parts]})), 24)
        for bad in (parts[:20], parts + [parts[-1]], parts + [dict(parts[-1], Y=24)]):
            with self.assertRaises(ValueError):
                saved.sections({"sections": bad})

    def test_mixed_26_3_palette_and_non_crossing_words(self):
        normal = {"id": "minecraft:chorus_flower", "properties": {"age": "5"}}
        subject = {"Name": "minecraft:chorus_flower", "Properties": {"age": "5"}}
        self.assertEqual(saved.state(normal), saved.state(subject))
        self.assertEqual(saved.state({"": "minecraft:air"}), saved.state("minecraft:air"))
        # 17 entries need 5 bits. Exactly 12 fit in one signed 64-bit word.
        values = [f"minecraft:test{i}" for i in range(17)]
        packed = {"palette": values, "data": (16 << 55, 1) + (0,) * 340}
        self.assertEqual(saved.cells(packed, biome=False)[11:13], [saved.state(values[16]), saved.state(values[1])])
        for invalid in ({"palette": []}, dict(packed, data=(0,)), dict(packed, data=(31,) + (0,) * 341)):
            with self.assertRaises(ValueError):
                saved.cells(invalid, biome=False)

    def test_report_default_basalt_separately_but_never_hide_a_rotated_state(self):
        actual = sections({"Name": "minecraft:basalt", "Properties": {"axis": "y"}})
        expected = sections("minecraft:basalt")
        actual[23]["block_states"] = {"palette": ["minecraft:basalt",
                                                  {"Name": "minecraft:basalt", "Properties": {"axis": "x"}}],
                                      "data": (0,) * 255 + (1 << 60,)}
        actual[23]["biomes"] = {"palette": ["minecraft:the_end", "nullscape:shadowlands"],
                                "data": (-(1 << 63),)}
        counts, first = saved.differences(actual, expected)
        self.assertEqual(counts["block_states"], 98304)
        self.assertEqual(counts["biomes"], 1536)
        self.assertEqual(counts["raw_states"], 23 * 4096 + 1)
        self.assertEqual(counts["default_basalt"], 23 * 4096)
        self.assertEqual(counts["different_block_states"], 1)
        self.assertEqual(counts["different_biomes"], 1)
        self.assertEqual(first["block_states"][:3], (15, 383, 15))
        self.assertEqual(first["biomes"][:3], (3, 95, 3))
