"""Synthetic controls for the explicit current owner-formation receipt profile."""

import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import unittest

import fast_scenario

import saints_owner_formation_receipt as historical
import saints_owner_formation_receipt_26_4_1 as current


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "pumpkin" / "assets"
SCENE = ROOT / "tests" / "fixtures" / "saints-owner-formation-26-4-1" / "scenario.txt"
WRAPPER = ROOT / "scripts" / "qualify-saints-owner-formation-26-4-1.sh"


def record(packet_id, payload):
    return struct.pack(">iI", packet_id, len(payload)) + payload


def overlay(packet_id, message):
    data = json.dumps(message, separators=(",", ":")).encode()
    return record(packet_id, bytes((len(current.CHANNEL),)) + current.CHANNEL + data)


def frames(packet_id, phase, z, entity=8, active=True):
    return overlay(packet_id, {
        "type": "brain", "entity": entity, "name": "saintsdragons:cindervane",
        "tamed": True, "order": "follow", "flying": True, "target": None,
        "behaviours": [{"key": 6, "name": "follow_owner", "running": active}],
    }) + overlay(packet_id, {
        "type": "path", "entity": entity, "landing": False,
        "route": {"mode": "flight", "target": [current.OWNER_X[phase], 246, z]},
    })


def valid(packet_id):
    return frames(packet_id, 0, 1029.5) * 3 + frames(packet_id, 1, 1031.0) * 2


class OwnerFormationCurrentProfileTests(unittest.TestCase):
    def manifests(self):
        return (
            current.bounded_read(ASSETS / "packets.json", current.MAX_MANIFEST),
            current.bounded_read(ASSETS / "game_version.json", current.MAX_MANIFEST),
        )

    def test_exact_current_metadata_and_historical_default(self):
        packets, game = self.manifests()
        current.verify_historical_helpers()
        current.verify_profile(packets, game)
        self.assertEqual(current.CURRENT_CUSTOM_PAYLOAD, 25)
        self.assertEqual(current.REGISTRY_VERSION, 778)
        self.assertEqual(current.ADVERTISED_PROTOCOL, 779)
        self.assertEqual(historical.CUSTOM_PAYLOAD, 24)
        self.assertEqual(historical.verify(valid(24), True), (8, [3, 2]))

    def test_unmatched_metadata_refuses(self):
        packets, game = self.manifests()
        for p, g in ((packets + b" ", game), (packets, game + b" ")):
            with self.assertRaises(ValueError):
                current.verify_profile(p, g)

    def test_current_packets_only_and_old_id_ignored(self):
        old_frames = valid(24)
        unrelated = record(24, b"\xff\xff\xff\xff\xff") + record(1, b"x")
        self.assertEqual(current.verify(old_frames + unrelated + valid(25)), (8, [3, 2]))
        with self.assertRaises(ValueError):
            current.verify(old_frames)

    def test_current_target_actor_and_phase_refusals(self):
        for data in (
            frames(25, 0, 1029.5) * 2 + frames(25, 1, 1029.5) * 2,
            frames(25, 0, 1029.5) * 2 + frames(25, 1, 1031.0, entity=9) * 2,
            frames(25, 0, 1029.5) * 2 + frames(25, 1, 1031.0, active=False) * 2,
            frames(25, 0, 1029.5) * 2,
            valid(25) + frames(25, 0, 1029.5),
        ):
            with self.subTest(length=len(data)):
                with self.assertRaises(ValueError):
                    current.verify(data)

    def test_current_fixture_static_parser_and_shell_syntax_only(self):
        lines, _settings = fast_scenario.read_strict_scenario(SCENE)
        self.assertEqual(lines.count("start"), 1)
        self.assertEqual(lines.count("stop"), 1)
        self.assertEqual(
            [line.rsplit(" ", 1)[-1] for line in lines if "&& tick query completed " in line],
            ["501", "502", "503", "504"],
        )
        named = [line for line in lines if line.startswith("cmd summon ")]
        self.assertEqual(len(named), 1)
        self.assertTrue(named[0].startswith("cmd summon saintsdragons:cindervane "))
        self.assertFalse(any(line.startswith("mods ") for line in lines))
        bash = shutil.which("bash")
        if bash is not None:
            environment = dict(os.environ)
            environment.pop("BASH_ENV", None)
            # Shell parser only: never launch the script, bot, server or package.
            subprocess.run(
                [bash, "--noprofile", "--norc", "-n", str(WRAPPER)],
                check=True, env=environment, capture_output=True,
            )

    def test_current_malformed_frames_and_json_refuse(self):
        header = bytes((len(current.CHANNEL),)) + current.CHANNEL
        for data in (
            b"", b"\x00", valid(25)[:-1],
            record(25, b"\xff\xff\xff\xff\xff"),
            record(25, header + b'{"type":"path","type":"brain"}'),
            record(25, header + b'{"type":"path","target":NaN}'),
        ):
            with self.assertRaises(ValueError):
                current.verify(data)


if __name__ == "__main__":
    unittest.main()
