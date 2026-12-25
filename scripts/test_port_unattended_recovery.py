"""Player-free transfer replay is additional to the existing manual recovery matrix."""
from copy import deepcopy
from pathlib import Path
import tomllib
import unittest

from port_recovery import render


class Unattended(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/recruits-upkeep-armor.toml"
        cls.row = tomllib.loads(cls.fixture.read_text(encoding="utf-8"))
        cls.name = "recruits-upkeep-armor-unattended-before-transfer-commit.txt"

    def test_opt_in_preserves_each_existing_case_and_replays_without_a_player(self):
        base = dict(self.row)
        del base["unattended"]
        original = render(base)
        extended = render(self.row)
        case = extended.pop(self.name).decode()
        self.assertEqual(original, extended)
        for name, raw in original.items():
            self.assertEqual(raw, (self.fixture.parents[1] / "scenarios" / name).read_bytes().replace(b"\r\n", b"\n"))
        after, reconnected = case.split("\nstart frozen\n")[1].split("\nbotstart alice\n")
        self.assertEqual(after.count("unless entity @a if loaded"), 3)
        self.assertIn("cmd tick sprint 400t", after)
        self.assertIn("cmd save-all flush\nawait 60 Saved the game\nstop\nstart\n", after)
        self.assertNotIn("\nbot", after)
        self.assertIn("slot 6 minecraft:apple 3", reconnected)
        self.assertEqual(case.count("start-crash"), 1)

    def test_rejects_unbounded_or_unproven_variants(self):
        for field, value in (("ticks", True), ("ticks", 0), ("ticks", 1201), ("observer", "two players"),
                             ("before_marker", "absent"), ("settled_marker", "armor-before"),
                             ("reconnect_at", "bot cmd invented")):
            with self.subTest(field=field, value=value):
                row = deepcopy(self.row)
                row["unattended"][field] = value
                with self.assertRaises(ValueError):
                    render(row)
        for addition in ("\nbotstart intruder", "\ncmd tick unfreeze", "\ncmd setblock 1 1 1 air"):
            row = deepcopy(self.row)
            row["settled"] += addition
            with self.assertRaises(ValueError):
                render(row)
        for line in (self.row["settled"].splitlines()[1],
                     next(s for s in self.row["settled"].splitlines() if "armor-visit-finished" in s)):
            row = deepcopy(self.row)
            row["settled"] += "\n" + line
            with self.assertRaises(ValueError):
                render(row)
        row = deepcopy(self.row)
        row["settled"] = row["settled"].replace("1036 1036\n", "1048576 1048576\n")
        with self.assertRaises(ValueError):
            render(row)
