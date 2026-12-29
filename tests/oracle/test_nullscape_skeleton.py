"""Offline checks for the two retained Nullscape starts. No server or pack needed."""
from contextlib import redirect_stdout
import gzip
from io import StringIO
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import call, patch

import nullscape_skeleton as skeleton


def field(tag, name, value):
    key = name.encode()
    return struct.pack(">BH", tag, len(key)) + key + value


def comp(name, value):
    return field(10, name, value + b"\x00")


class NullscapeSkeletonTests(unittest.TestCase):
    def test_only_bare_bone_blocks_use_the_vertical_default(self):
        pos = (0, 16, 0)
        expected = {pos: "y"}
        vertical = {pos: (skeleton.BONE, (("axis", "y"),))}

        def observe(block):
            record = {"sections": [{"Y": y, "block_states": {"palette": [block]}} for y in range(24)]}
            with patch.object(skeleton.saved, "chunk", return_value=record):
                return skeleton.observe(None, pos + pos, expected, exact=True)

        self.assertEqual(observe(skeleton.BONE), vertical)
        for entry in ({"id": skeleton.BONE, "properties": {"axis": "x"}},
                      {"id": skeleton.BONE, "properties": {"axis": "y", "unexpected": "true"}},
                      skeleton.AIR):
            direct, native, java = skeleton.final_differences(expected, vertical, observe(entry))
            self.assertEqual(set(direct), {pos})
            self.assertFalse(native)
            self.assertEqual(set(java), {pos})

    def test_positional_rule_uses_java_int_before_long(self):
        # JDK Random.nextFloat()*2^24, including both sides of X overflow.
        for pos, numerator in [
            ((0, 0, 0), 12263604), ((-6234, 138, -1319), 3247547),
            ((1810, 125, -300), 7720594), ((685, 20, 0), 7632907),
            ((687, 20, 0), 9625504), ((-687, 20, 0), 6063611),
        ]:
            self.assertEqual(skeleton.sample(pos), numerator / (1 << 24))

    def test_rotation_changes_direction_but_not_vertical_axis(self):
        rotate = skeleton.rotate
        self.assertEqual(rotate((2, 3, 4), "x", "CLOCKWISE_180"), ((-2, 3, -4), "x"))
        for old, new in [("x", "z"), ("y", "y"), ("z", "x")]:
            self.assertEqual(rotate((2, 3, 4), old, "COUNTERCLOCKWISE_90"), ((4, 3, -2), new))
        with self.assertRaises(ValueError):
            rotate((2, 3, 4), "x", "NONE")

    def test_start_rejects_a_changed_processor_or_second_piece(self):
        part = {
            "PosX": 1808, "PosY": 116, "PosZ": -288, "id": "minecraft:jigsaw",
            "rotation": "COUNTERCLOCKWISE_90", "BB": (1808, 116, -331, 1851, 162, -288),
            "pool_element": {"projection": "rigid", "location": "nullscape:skeleton/2",
                             "processors": "nullscape:disintegrate_80"},
        }
        key = "nullscape:dragon_skeleton"
        start = {"id": key, "ChunkX": 113, "ChunkZ": -18, "Children": [part]}
        record = {"structures": {"starts": {key: start}}}
        self.assertEqual(skeleton.start(record, "east"), part["BB"])
        start["id"] = "minecraft:end_city"
        with self.assertRaises(ValueError):
            skeleton.start(record, "east")
        del start["id"]
        self.assertEqual(skeleton.start(record, "east"), part["BB"])
        start["Children"].append(part)
        with self.assertRaises(ValueError):
            skeleton.start(record, "east")
        start["Children"].pop()
        part["pool_element"]["processors"] = "nullscape:disintegrate_50"
        with self.assertRaises(ValueError):
            skeleton.start(record, "east")

    def test_axis_and_extra_bones_checked_across_negative_chunk_seam(self):
        air = "minecraft:air"
        bone = {"id": skeleton.BONE, "properties": {"axis": "z"}}

        def fake_chunk(folder, cx, cz):
            self.assertIn((cx, cz), [(-1, -1), (0, -1)])
            # All air except X=-1, 0 and 1 at Y=16, Z=-1.
            bits = (1 << 60) if cx < 0 else 17
            words = (0,) * 15 + (bits,) + (0,) * 240
            return {"sections": [{"Y": y, "block_states": {"palette": [air, bone], "data": words}}
                                 for y in range(24)]}

        expected = {(-1, 16, -1): "z", (0, 16, -1): "x", (2, 16, -1): "air"}
        with patch.object(skeleton.saved, "chunk", fake_chunk):
            result = skeleton.observe(None, (-1, 16, -1, 2, 16, -1), expected)
        self.assertEqual(skeleton.problems(expected, result),
                         {(0, 16, -1): ("x", "z"), (1, 16, -1): ("not a bone", "z")})
        with self.assertRaises(ValueError):
            skeleton.problems(expected, {})
        with self.assertRaises(ValueError):
            skeleton.problems({}, {})

    def test_saved_identity_agrees_with_both_current_26_4_1_paths_and_legacy_seed(self):
        def seed_bytes(value):
            return field(4, "seed", struct.pack(">q", value))

        def version_bytes():
            return field(3, "DataVersion", struct.pack(">i", skeleton.saved.DATA_VERSION))

        def write(path, payload):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(gzip.compress(b"\x0a\x00\x00" + payload + b"\x00"))

        with TemporaryDirectory() as tmp:
            run = Path(tmp)
            world = run / "world"
            level = world / "level.dat"
            legacy = comp("WorldGenSettings", seed_bytes(12345))
            write(level, comp("Data", version_bytes()))
            with self.assertRaisesRegex(ValueError, "saved seed"):
                skeleton.saved.saved_identity(run)
            write(level, comp("Data", version_bytes() + legacy))
            skeleton.saved.saved_identity(run)

            write(level, comp("Data", version_bytes()))
            primary = world / "data/minecraft/world_gen_settings.dat"
            alternate = world / "dimensions/minecraft/overworld/data/minecraft/world_gen_settings.dat"
            write(primary, comp("data", version_bytes() + seed_bytes(12345)))
            skeleton.saved.saved_identity(run)
            write(alternate, comp("Data", version_bytes() + seed_bytes(54)))
            with self.assertRaisesRegex(ValueError, "saved seed"):
                skeleton.saved.saved_identity(run)
            write(alternate, comp("Data", version_bytes() + seed_bytes(12345)))
            skeleton.saved.saved_identity(run)
            write(alternate, seed_bytes(12345) + comp("Data", seed_bytes(54)))
            with self.assertRaisesRegex(ValueError, "ambiguous settings"):
                skeleton.saved.saved_identity(run)
            write(alternate, comp("Data", version_bytes() + seed_bytes(12345)))

            write(level, comp("Data", field(3, "DataVersion", struct.pack(">i", 5001))))
            with self.assertRaisesRegex(ValueError, "level.dat"):
                skeleton.saved.saved_identity(run)

    def test_final_mode_reads_both_captures_and_refuses_a_partial_seam(self):
        air = "minecraft:air"
        bone = {"id": skeleton.BONE, "properties": {"axis": "z"}}
        wrong = {"Name": skeleton.BONE, "Properties": {"axis": "x"}}
        boxes = (-1, 16, -1, 2, 16, -1)
        expected = {(-1, 16, -1): "z", (0, 16, -1): "z", (2, 16, -1): "air"}
        native, java = Path("test-native"), Path("test-java")
        discrepancy = False
        partial = False

        def fake_record(folder, x, z):
            on_java = folder == java / skeleton.saved.REGION
            self.assertIn(folder, [native / skeleton.saved.REGION, java / skeleton.saved.REGION])
            self.assertIn((x, z), [(-1, -1), (0, -1)])
            # X=-1 in one region, X=0 in the adjacent region, Z=-1 throughout.
            bits = (1 << 60) if x < 0 else 1
            if on_java and x == 0 and discrepancy:
                bits = 18  # wrong X-axis at 0; one extra bone at 1
            status = "minecraft:spawn" if on_java and x == 0 and partial else "minecraft:full"
            sections = [{"Y": y, "block_states": {"palette": [air]}} for y in range(24)]
            sections[1]["block_states"] = {"palette": [air, bone, wrong], "data": (0,) * 15 + (bits,) + (0,) * 240}
            return {"xPos": x, "zPos": z, "Status": status,
                    "DataVersion": skeleton.saved.DATA_VERSION, "sections": sections}

        output = StringIO()
        with patch.object(skeleton.terrain, "pinned_pack", return_value={}), \
                patch.object(skeleton.saved, "check_jar") as checked_jar, \
                patch.object(skeleton.saved, "saved_identity") as identity, \
                patch.object(skeleton, "read_probes", return_value=0) as probes, \
                patch.object(skeleton, "reference", return_value=[("fixture", boxes, expected)]) as anchors, \
                patch.object(skeleton.saved, "anvil_record", side_effect=fake_record), redirect_stdout(output):
            skeleton.check(native, java, java_final=True)
            checked_jar.assert_called_once_with(java)
            self.assertEqual(identity.call_args_list, [call(native), call(java)])
            self.assertEqual(probes.call_args_list, [call(native, {}, java=False), call(java, {}, java=True)])
            anchors.assert_called_once_with(java, {}, final=True)
            self.assertIn("Matched 3 template positions", output.getvalue())

            discrepancy = True
            with self.assertRaisesRegex(ValueError, r"direct=2, native/model=0, Java/model=2"):
                skeleton.check(native, java, java_final=True)

            partial = True
            with self.assertRaisesRegex(ValueError, r"expected minecraft:full"):
                skeleton.check(native, java, java_final=True)

            with self.assertRaisesRegex(ValueError, "must be separate"):
                skeleton.check(java, java, java_final=True)

    def test_direct_agreement_does_not_excuse_both_worlds_missing_the_skeleton(self):
        pos = (0, 16, 0)
        expected = {pos: "z"}
        missing = {pos: (skeleton.AIR, ())}
        direct, native, java = skeleton.final_differences(expected, missing, missing)
        self.assertEqual(direct, {})
        self.assertIn(pos, native)
        self.assertIn(pos, java)
        for incomplete in ((missing, {}), ({}, missing)):
            with self.assertRaisesRegex(ValueError, "incomplete skeleton observation"):
                skeleton.final_differences(expected, *incomplete)


if __name__ == "__main__":
    unittest.main()
