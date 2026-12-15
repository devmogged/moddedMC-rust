"""Protect hand-edited scenarios and the transaction decision each boot must observe."""

import tempfile
import tomllib
import unittest
from pathlib import Path

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
GRID = TESTS / "fixtures/refinedstorage-grid-external.toml"


class RecoveryTest(unittest.TestCase):
    def test_grid_replays_exact_decision_twice(self):
        cases = port_recovery.render(tomllib.loads(GRID.read_text(encoding="utf-8")))
        self.assertEqual(len(cases), 4)
        for suffix, point in (("normal", None),
                              ("before-transfer-commit", "host_before_transfer_commit"),
                              ("after-transfer-commit", "host_after_transfer_commit"),
                              ("before-transfer-retirement", "host_before_transfer_retirement")):
            body = cases[f"refinedstorage-grid-external-{suffix}.txt"].decode()
            self.assertEqual(body.count("bot inventory-click"), 1)
            if point:
                self.assertIn(f"start-crash {point}\n", body)
                self.assertIn(f"await-crash\nexpect injected process termination at {point}\n", body)
            else:
                self.assertNotIn("start-crash", body)
            first, second = body.rsplit("\nstart\n", 2)[1:]
            for boot in (first, second):
                if suffix == "before-transfer-commit":
                    self.assertIn("if data block 3 150 3 Items", boot)
                    self.assertIn("No items were found on player tester", boot)
                    self.assertNotIn("Inventory[", boot)
                else:
                    self.assertIn("if data entity tester Inventory", boot)
                    self.assertIn("Marker:47", boot)
                    self.assertIn(r"block data: \[\]", boot)

    def test_overflow_fixtures_match(self):
        spec = TESTS / "fixtures/storagenetwork-overflow.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])

    def test_invalid_actions_and_names_are_refused(self):
        row = tomllib.loads(GRID.read_text(encoding="utf-8"))
        for change in ({"name": "../grid"}, {"mods": ["../untrusted"]}, {"drop": "yes"},
                       {"names": {"host_after_drop_retirement": "missing"}},
                       {"names": {"normal": "before-transfer-commit"}},
                       {"trigger": "cmd save-all\n  start-crash host_after_transfer_commit"},
                       {"before": "cmd say looks good"}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | change)

    def test_all_outputs_checked_before_any_write(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "fixture.toml"
            source.write_bytes(GRID.read_bytes())
            names = port_recovery.generate(source, root, False)
            self.assertTrue(names)
            self.assertFalse(any(root.glob("*.txt")))
            port_recovery.generate(source, root, True)
            manual = root / "refinedstorage-grid-external-before-transfer-retirement.txt"
            original = manual.read_bytes()
            source.write_text(source.read_text(encoding="utf-8").replace("Marker:47", "Marker:92"), encoding="utf-8")
            for data in (b"manual\n", original + b"# important local test\n"):
                manual.write_bytes(data)
                with self.assertRaisesRegex(ValueError, "manual or edited"):
                    port_recovery.generate(source, root, True)
                self.assertEqual(manual.read_bytes(), data)
                self.assertEqual(port_recovery.generate(source, root, False), names)
            manual.write_bytes(original.replace(b"\n", b"\r\n"))
            self.assertEqual(port_recovery.generate(source, root, True), names)
            self.assertEqual(port_recovery.generate(source, root, False), [])
