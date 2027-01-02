"""Offline tests for the 26.4.1 End comparator; no pack or Java server needed."""
from contextlib import redirect_stdout
import gzip
import io
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import zlib

import nullscape_chorus as chorus
import nullscape_saved as saved
import nullscape_spikes as spikes


def sections(block="minecraft:air", biome="minecraft:the_end"):
    return [{"Y": y, "block_states": {"palette": [block]}, "biomes": {"palette": [biome]}}
            for y in range(24)]


def terrain(x=-1, z=0, *, version=5141, status=b"minecraft:full"):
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


def metadata_field(tag, name, value):
    key = name.encode()
    return struct.pack(">BH", tag, len(key)) + key + value


def metadata_compound(name, tags):
    return metadata_field(10, name, tags + b"\0")


def metadata_number(name, value, *, width):
    tag, fmt = {4: (3, ">i"), 8: (4, ">q")}[width]
    return metadata_field(tag, name, struct.pack(fmt, value))


def write_metadata(path, tags):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(gzip.compress(metadata_compound("", tags)))


class SavedTerrain(unittest.TestCase):
    def test_strict_terrain_checks_both_saved_worlds_before_parsing_captures(self):
        with TemporaryDirectory() as tmp:
            native, java = Path(tmp) / "native", Path(tmp) / "java"
            version = metadata_number("DataVersion", saved.DATA_VERSION, width=4)
            for run in (native, java):
                write_metadata(run / "world/level.dat", metadata_compound("Data", version))
            for run, seed in ((native, saved.SEED), (java, saved.SEED + 1)):
                settings = version + metadata_number("seed", seed, width=8)
                write_metadata(run / "world/data/minecraft/world_gen_settings.dat",
                               metadata_compound("data", settings))
            with patch.object(saved.terrain, "pinned_pack") as pack, patch.object(saved, "chunk") as chunk:
                for check in (saved.compare, spikes.check, chorus.check):
                    with self.assertRaisesRegex(ValueError, "incorrect saved seed"):
                        check(native, java)
                (java / "world/data/minecraft/world_gen_settings.dat").unlink()
                for check in (saved.compare, spikes.check, chorus.check):
                    with self.assertRaisesRegex(ValueError, "missing, conflicting"):
                        check(native, java)
                with self.assertRaisesRegex(ValueError, "must be separate"):
                    saved.compare(native, native)
                pack.assert_not_called()
                chunk.assert_not_called()

    def test_matching_saved_identity_does_not_replace_config_and_log_checks(self):
        with TemporaryDirectory() as tmp:
            native, java = Path(tmp) / "native", Path(tmp) / "java"
            version = metadata_number("DataVersion", saved.DATA_VERSION, width=4)
            seed = metadata_number("seed", saved.SEED, width=8)
            for run in (native, java):
                (run / "world/datapacks/nullscape").mkdir(parents=True)
                write_metadata(run / "world/level.dat",
                               metadata_compound("Data", version + metadata_compound("WorldGenSettings", seed)))
            native_config = native / "pumpkin.toml"
            native_config.write_text('seed = "1"\n')
            (java / "server.properties").write_text(f"level-seed={saved.SEED}\n")
            (native / "scenario.log").write_text("")
            with patch.object(saved.terrain, "pinned_pack", return_value={}), patch.object(saved, "chunk") as chunk:
                with self.assertRaisesRegex(ValueError, "wrong seed"):
                    saved.compare(native, java)
                native_config.write_text(f'seed = "{saved.SEED}"\n')
                with self.assertRaisesRegex(ValueError, "expected three 26.4.1 starts"):
                    saved.compare(native, java)
                chunk.assert_not_called()

    def test_separate_settings_require_real_version_and_conflict_checks(self):
        with TemporaryDirectory() as tmp:
            run = Path(tmp)
            version = metadata_number("DataVersion", saved.DATA_VERSION, width=4)
            other_version = metadata_number("DataVersion", 5001, width=4)
            seed = metadata_number("seed", saved.SEED, width=8)
            write_metadata(run / "world/level.dat", metadata_compound("Data", version))
            settings = run / "world/data/minecraft/world_gen_settings.dat"
            for payload in (metadata_compound("data", seed),
                            other_version + metadata_compound("data", version + seed),
                            version + metadata_compound("data", other_version + seed)):
                with self.subTest(payload=payload):
                    write_metadata(settings, payload)
                    with self.assertRaisesRegex(ValueError, "settings version"):
                        saved.saved_identity(run)
            for payload in (version + metadata_compound("data", seed),
                            metadata_compound("data", version + seed)):
                write_metadata(settings, payload)
                saved.saved_identity(run)

    def test_java_and_native_stage_keys_are_exclusive(self):
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            file = folder / "r.-1.0.mca"
            java = terrain().replace(b"Status", b"status")
            file.write_bytes(region(java))
            self.assertEqual(saved.chunk(folder, -1, 0)["status"], "minecraft:full")
            extra_stage = metadata_field(8, "Status", struct.pack(">H", 14) + b"minecraft:full")
            for bad in (java.replace(b"full", b"lite"), java.replace(b"status", b"other!"),
                        java[:-1] + extra_stage + b"\0"):
                file.write_bytes(region(bad))
                with self.assertRaisesRegex(ValueError, "expected minecraft:full"):
                    saved.chunk(folder, -1, 0)

    def test_separate_missing_header_and_overlapping_location_from_nbt_mismatch(self):
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            file = folder / "r.-1.0.mca"
            original = region(terrain())
            file.write_bytes(original)
            self.assertIsNone(saved.anvil_record(folder, -2, 0, sparse=True))
            with self.assertRaisesRegex(ValueError, "missing chunk"):
                saved.anvil_record(folder, -2, 0)
            file.write_bytes(original[:4096])
            with self.assertRaisesRegex(ValueError, "truncated Anvil header"):
                saved.chunk(folder, -1, 0)
            with self.assertRaisesRegex(ValueError, "truncated Anvil header"):
                saved.anvil_record(folder, -2, 0, sparse=True)

            for start, expected in ((0, "missing chunk"), (1, "invalid Anvil location")):
                data = bytearray(original)
                struct.pack_into(">I", data, 31 * 4, start * 256 + int(bool(start)))
                file.write_bytes(data)
                with self.assertRaisesRegex(ValueError, expected):
                    saved.chunk(folder, -1, 0)

            for wanted_length, other_offset, other_length in ((1, 2, 1), (2, 3, 1)):
                data = bytearray(original)
                struct.pack_into(">I", data, 31 * 4, 2 * 256 + wanted_length)
                struct.pack_into(">I", data, 30 * 4, other_offset * 256 + other_length)
                file.write_bytes(data + bytes(4096))
                # The requested slot still has the correct coordinates and payload.
                with self.assertRaisesRegex(ValueError, "overlapping Anvil sectors"):
                    saved.chunk(folder, -1, 0)

            data = bytearray(original)
            struct.pack_into(">I", data, 30 * 4, 3 * 256 + 1)
            file.write_bytes(data + bytes(4096))
            self.assertEqual(saved.chunk(folder, -1, 0)["xPos"], -1)
            file.write_bytes(region(terrain(0)))
            with self.assertRaisesRegex(ValueError, "misplaced chunk"):
                saved.chunk(folder, -1, 0)

    def test_signed_region_coordinates_damage_and_status(self):
        with TemporaryDirectory() as tmp:
            folder = Path(tmp)
            file = folder / "r.-1.0.mca"
            valid = region(terrain())
            file.write_bytes(valid)
            self.assertEqual(saved.chunk(folder, -1, 0)["xPos"], -1)
            for malformed in (valid[:8195], region(terrain(0)), region(terrain(version=5000)),
                              region(terrain(version=5023)),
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

    def test_mixed_26_4_1_palette_and_non_crossing_words(self):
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

    def test_block_resolution_biomes_keep_differences_inside_one_quart(self):
        names = ["minecraft:end_highlands", "minecraft:small_end_islands"]
        cells = saved.cells({"palette": names, "data": (2,) + (0,) * 63}, biome=True)
        self.assertEqual(len(cells), 4096)
        self.assertEqual(cells[:2], names)
        with self.assertRaisesRegex(ValueError, "wrong packed length"):
            saved.cells({"palette": names, "data": (2,)}, biome=True)

    def test_report_default_basalt_separately_but_never_hide_a_rotated_state(self):
        actual = sections({"Name": "minecraft:basalt", "Properties": {"axis": "y"}})
        expected = sections("minecraft:basalt")
        actual[23]["block_states"] = {"palette": ["minecraft:basalt",
                                                  {"Name": "minecraft:basalt", "Properties": {"axis": "x"}}],
                                      "data": (0,) * 255 + (1 << 60,)}
        actual[23]["biomes"] = {"palette": ["minecraft:the_end", "nullscape:shadowlands"],
                                "data": (0,) * 63 + (-(1 << 63),)}
        counts, first = saved.differences(actual, expected)
        self.assertEqual(counts["block_states"], 98304)
        self.assertEqual(counts["biomes"], 98304)
        self.assertEqual(counts["raw_states"], 23 * 4096 + 1)
        self.assertEqual(counts["default_basalt"], 23 * 4096)
        self.assertEqual(counts["different_block_states"], 1)
        self.assertEqual(counts["different_biomes"], 1)
        self.assertEqual(first["block_states"][:3], (15, 383, 15))
        self.assertEqual(first["biomes"][:3], (15, 383, 15))

    def test_east_grids_retain_core_and_both_outer_edges_without_double_counting(self):
        native, java = Path("native"), Path("java")
        reads = set()

        def read(folder, x, z):
            reads.add((folder, x, z))
            parts = sections()
            if folder == native / saved.REGION:
                if (x, z) == (122, -20):  # Only the shifted grid covers the northern vine seam.
                    parts[2]["block_states"] = {"palette": ["minecraft:air", "minecraft:twisting_vines"],
                                                "data": (1,) + (0,) * 255}
                if (x, z) == (120, -15):  # Only the centered grid covers its southwest corner.
                    parts[23]["biomes"] = {"palette": ["minecraft:the_end", "nullscape:infestation"],
                                           "data": (0,) * 63 + (-(1 << 63),)}
            return {"sections": parts, "xPos": x, "zPos": z, "DataVersion": 5141, "status": "minecraft:full"}

        out = io.StringIO()
        with patch.object(saved, "anvil_record", side_effect=read), redirect_stdout(out):
            with self.assertRaisesRegex(ValueError, "does not match"):
                saved.compare_grids(native, java, east=True)
        self.assertEqual(len(reads), 2 * (27 + 25 + 25 - 16))
        self.assertIn("3538944 block states: 0 raw differences", out.getvalue())
        self.assertIn("east centered: 25 FULL chunks, 0 state and 1 biome differences", out.getvalue())
        self.assertIn("east shifted: 25 FULL chunks, 1 state and 0 biome differences", out.getvalue())
        self.assertIn("first (1952, 32, -320)", out.getvalue())
        self.assertIn("first (1935, 383, -225)", out.getvalue())

    def test_east_requires_full_neighbors_even_if_the_core_matches(self):
        def read(folder, x, z):
            status = "minecraft:spawn" if (x, z) == (125, -20) else "minecraft:full"
            return {"sections": sections(), "xPos": x, "zPos": z, "DataVersion": 5141, "Status": status}

        with patch.object(saved, "anvil_record", side_effect=read), redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(ValueError, "minecraft:full 26.4.1 chunk at 125 -20"):
                saved.compare_grids(Path("native"), Path("java"), east=True)
