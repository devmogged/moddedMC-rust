"""Exercise timed local recipes separately from atomic transfer fault injection."""

from copy import deepcopy
from pathlib import Path
import tomllib
import unittest

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
SPEC = TESTS / "fixtures/sophisticated-storage-cooking-provider.toml"


class CheckpointTest(unittest.TestCase):
    def setUp(self):
        self.row = tomllib.loads(SPEC.read_text(encoding="utf-8"))
        self.spec = self.row["machine"]["checkpoint"]

    def test_checkpoint_replays_saved_work_without_faking_a_journal(self):
        self.assertEqual(port_recovery.generate(SPEC, TESTS / "scenarios", False), [])
        cases = port_recovery.render(self.row)
        self.assertEqual(len(cases), 1)
        body = next(iter(cases.values())).decode()
        self.assertIn("config-file ../fixtures/", body)
        self.assertNotIn("host_", body)
        self.assertEqual(body.count("cmd tick step "), 2)
        self.assertEqual(body.count("Marker:2091"), 6)  # Initial placement and all five images.
        first, second = body.split("cmd save-all flush\nawait 30 Saved the game\ncrash\n\nstart frozen\n")
        self.assertLess(first.index("machine-ready"), first.index("cmd tick step 65"))
        self.assertLess(first.index("cmd tick step 65"), first.index("machine-partial"))
        self.assertLess(second.index("machine-restored"), second.index("cmd tick step 70"))
        self.assertLess(second.index("machine-done"), second.index("\nstop\n\nstart\n"))
        self.assertIn("machine-reloaded", second)
        self.assertEqual(body.count("burn:0,progress:0"), 4)
        restored = next(line for line in second.splitlines() if "machine-restored" in line)
        self.assertIn('Items[{Slot:2b,id:"minecraft:glass",count:1}]', restored)
        self.assertIn('unless data block 1027 100 1025 Items[1]', restored)
        self.assertIn('"sophisticatedstorage:cooking".Items[2]', restored)
        self.assertIn("unless entity @e[type=minecraft:item,", restored)

    def test_bad_boundaries_or_paths_cannot_shorten_a_check(self):
        for changes in [dict(ticks=[0, 50]), dict(ticks=[True, 3]), dict(ticks=[2]),
                        dict(config=["../wrong.json", "demo/run.json"]), dict(config=["demo.json", "bad\nstop.json"]),
                        dict(settled_guard="if data block 1 2 3 Items\ncrash"), dict(intermediate=[]),
                        dict(intermediate=self.spec["intermediate"] * 2),
                        dict(intermediate=self.row["machine"]["catalysts"])]:
            row = deepcopy(self.row)
            row["machine"]["checkpoint"].update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                port_recovery.render(row)
        for path in ['A."namespace:key".Items[0]', 'A[00].Items', 'A."namespace:bad key"', "Items\nstop"]:
            row = deepcopy(self.row)
            row["machine"]["checkpoint"]["intermediate"][0]["path"] = path
            with self.subTest(path=path), self.assertRaises(ValueError):
                port_recovery.render(row)
        for changes in [dict(drop={}), dict(exact_slots=False)]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                port_recovery.render(self.row | {"machine": self.row["machine"] | changes})
        for changes in [dict(prepare="start\ncmd tick step 1"), dict(name="../oops"), dict(mods=["bad/path"])]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                port_recovery.render(self.row | changes)

    def test_partial_image_must_be_observable_and_fully_slotted(self):
        self.spec.pop("config")
        self.spec.pop("settled_guard")
        self.assertNotIn(b"config-file", next(iter(port_recovery.render(self.row).values())))
        self.spec["intermediate"] = [
            {k: v for k, v in item.items() if k != "consume"} for item in self.row["machine"]["inputs"]
        ]
        with self.assertRaisesRegex(ValueError, "distinguish"):
            port_recovery.render(self.row)
        self.spec["intermediate"][0].pop("slot")
        self.spec["intermediate"][0]["path"] = "Intermediate"
        with self.assertRaisesRegex(ValueError, "explicit checkpoint"):
            port_recovery.render(self.row)
