"""Synthetic schema/receipt tests only; no game, renderer or native library is executed."""
import copy
import importlib.util
import json
import math
from pathlib import Path
import re
import tempfile
import unittest
from zipfile import ZipFile

FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/living-look-rig"


def source_module(name, filename):
    spec = importlib.util.spec_from_file_location(name, FIXTURE / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


check = source_module("living_look_receipt_test", "verify_report.py")
pack = source_module("living_look_pack_test", "pack.py")
SCENE = check.SCENE.read_text(encoding="utf-8")


def mock_report():
    """An in-memory positive-schema control, not a captured game report."""
    steps, witnesses, clips = check.scene_steps(SCENE)
    rows = [{"line": line, "step": step, "status": "PASS", "result": {}, "detail": None}
            for line, step in steps]
    for row in rows:
        if row["step"].startswith("expect "):
            pattern = row["step"][7:]
            text = pattern.removesuffix("$")
            row["result"] = {"line": text}

    def sample(kind, pose, tick, angle_x=0, angle_y=0, flag=0, elapsed=9):
        return {"entity": check.RIGS[kind][0], "runtime_id": 14 if kind == "rigged" else 15,
                "custom": True, "visible": True, "renderer": "living_look_rig:" + kind,
                "texture": "living_look_rig:textures/entity/checker.png", "pose": pose,
                "animation": pose, "model_pass.base.parts": check.BASE_PARTS,
                "model_pass.accent.parts": ["accent"], "model_pass.accent.mode": "EMISSIVE",
                "model_pass.accent.correct_type": True, "client_tick": tick,
                "elapsed_ticks": elapsed, "duration_ticks": 8, "keyframe_index": 0,
                "part_pose.look_joint": [0, -8, 0, angle_x, angle_y, 0, 1, 1, 1],
                "part_pose.motion_flag": [0, -4, 4, 0, flag, 0, 1, 1, 1]}

    def bounds(kind, body, head):
        uuid, x = check.RIGS[kind]
        return {"entity": uuid, "runtime_id": 14 if kind == "rigged" else 15,
                "carrier_type": "minecraft:pig", "logical_type": "living_look_rig:" + kind,
                "baby": False, "position_x": x, "position_y": 150, "position_z": .5,
                "body_yaw": body, "head_yaw": head}

    phases = {"baseline": (0, 0, 0, -.1), "positive": (0, 20, 40, .2),
              "steady": (45, 45, 40, -.2), "negative": (45, 25, -40, .1)}
    for index, ((phase, kind), i) in enumerate(witnesses.items()):
        body, head, pitch, flag = phases[phase]
        pitch_line = f"Pig has the following entity data: {pitch}.0f"
        rows[i]["result"] = {"output": [pitch_line]}
        rows[i + 1]["result"] = {"line": pitch_line}
        rows[i + 2]["result"] = bounds(kind, body, head)
        pitch_radians = math.radians(max(-12, min(12, pitch))) if kind == "rigged" else 0
        yaw_radians = math.radians(max(-12, min(12, head - body))) if kind == "rigged" else 0
        rows[i + 3]["result"] = sample(kind, "idle", 20 + index, pitch_radians, yaw_radians,
                                        flag, elapsed=9 + index)
        rows[i + 4]["result"] = bounds(kind, body, head)
    rows[clips["walk_first"]]["result"] = sample("rigged", "walk", 40, flag=-.2, elapsed=9)
    rows[clips["walk_later"]]["result"] = sample("rigged", "walk", 45, flag=.5, elapsed=12)
    end = sample("rigged", "finite", 50, elapsed=6)
    end.update(duration_ticks=4, keyframe_index=-1, animation_progress=1)
    rows[clips["finite_end"]]["result"] = end
    return {"status": "PASS", "error": None, "steps": rows}, witnesses, clips


class LivingLookRigTests(unittest.TestCase):
    def test_independent_authored_package_has_only_own_models_and_checker_tiles(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            native, member = pack.native_names()
            library = root / native
            # Deliberately inert bytes; the test exercises the packer, not native load.
            library.write_bytes(b"synthetic non-executable packaging control")
            output = pack.pack(library, root / "fresh")
            with ZipFile(output) as archive:
                prefix = "assets/living_look_rig/"
                self.assertEqual(set(archive.namelist()), {"mod.json", member,
                    prefix + "textures/entity/checker.png", prefix + "textures/entity/mark.png",
                    prefix + "moddedmc/mob_models/rigged.json", prefix + "moddedmc/mob_models/plain.json"})
                self.assertEqual(archive.read(member), library.read_bytes())
                rigged = json.loads(archive.read(prefix + "moddedmc/mob_models/rigged.json"))
                plain = json.loads(archive.read(prefix + "moddedmc/mob_models/plain.json"))
                self.assertEqual(plain, {key: value for key, value in rigged.items()
                                         if key not in {"look_transforms", "equipment_anchors"}})
                self.assertEqual({a["slot"] for a in rigged["equipment_anchors"]}, {"mainhand", "offhand"})
                self.assertNotEqual(pack.png(), pack.png(mark=True))
                self.assertEqual(archive.read(prefix + "textures/entity/checker.png"), pack.png())
                self.assertEqual(archive.read(prefix + "textures/entity/mark.png"), pack.png(mark=True))
            with self.assertRaises(FileExistsError):
                pack.pack(library, root / "fresh")

    def test_complete_mock_receipt_is_local_pose_only(self):
        report, _, _ = mock_report()
        receipt = check.verify(report, SCENE)
        self.assertEqual(len(receipt["looks"]), 8)
        self.assertFalse(receipt["item_submissions_observed"])
        self.assertFalse(receipt["pixels_observed"])

    def test_refuses_absolute_yaw_wrong_sign_stale_basis_and_unprepared_control(self):
        report, witnesses, _ = mock_report()
        mutations = [
            (witnesses["steady", "rigged"] + 3, "part_pose.look_joint", [0,-8,0,math.radians(12),math.radians(12),0,1,1,1]),
            (witnesses["negative", "rigged"] + 3, "part_pose.look_joint", [0,-8,0,math.radians(-12),math.radians(12),0,1,1,1]),
            (witnesses["positive", "rigged"] + 4, "head_yaw", 8),
            (witnesses["positive", "rigged"] + 3, "runtime_id", 15),
            (witnesses["positive", "plain"] + 3, "client_tick", report["steps"][witnesses["positive", "rigged"] + 3]["result"]["client_tick"]),
            (witnesses["positive", "plain"] + 3, "part_pose.look_joint", [0,-8,0,.2,.2,0,1,1,1]),
            (witnesses["negative", "rigged"] + 3, "visible", False),
            (witnesses["steady", "rigged"] + 2, "head_yaw", 5),
        ]
        for row, field, value in mutations:
            bad = copy.deepcopy(report)
            bad["steps"][row]["result"][field] = value
            with self.subTest(field=field, row=row), self.assertRaises(ValueError):
                check.verify(bad, SCENE)

    def test_refuses_unmeasured_pitch_incomplete_hand_marker_and_flat_walk_samples(self):
        report, witnesses, clips = mock_report()
        mutations = [
            (witnesses["positive", "rigged"], "output", []),
            (witnesses["negative", "rigged"], "output", ["Pig has the following entity data: 40.0f"]),
            (clips["walk_later"], "part_pose.motion_flag", report["steps"][clips["walk_first"]]["result"]["part_pose.motion_flag"]),
            (clips["finite_end"], "client_tick", report["steps"][clips["walk_later"]]["result"]["client_tick"]),
        ]
        for row, field, value in mutations:
            bad = copy.deepcopy(report)
            bad["steps"][row]["result"][field] = value
            with self.subTest(field=field, row=row), self.assertRaises(ValueError):
                check.verify(bad, SCENE)
        hand = next(i for i, row in enumerate(report["steps"]) if row["step"] == "expect LOOK_MAIN_ONLY$")
        bad = copy.deepcopy(report)
        bad["steps"][hand]["result"]["line"] = "LOOK_OFF_ONLY"
        with self.assertRaises(ValueError):
            check.verify(bad, SCENE)
        bad = copy.deepcopy(report)
        bad["steps"].pop()
        with self.assertRaises(ValueError):
            check.verify(bad, SCENE)


if __name__ == "__main__":
    unittest.main()
