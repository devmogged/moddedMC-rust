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

    def test_balances_and_automatic_retry(self):
        for kind in ("stationary", "mounted"):
            spec = TESTS / f"fixtures/create-new-age-{kind}-transfer.toml"
            self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        mounted = TESTS / "fixtures/create-new-age-mounted-transfer.toml"
        cases = port_recovery.render(tomllib.loads(mounted.read_text(encoding="utf-8")))
        first, second = cases["create-new-age-mounted-transfer-before-transfer-commit.txt"].decode().rsplit("\nstart\n", 2)[1:]
        frozen, retry = first.split("\ncmd tick unfreeze\n")
        self.assertTrue(frozen.startswith("cmd tick freeze\n"))
        self.assertIn("block data: 5000L$", frozen)
        self.assertIn("block data: 1999000$", frozen)
        for observation in (retry, second):
            self.assertIn("block data: 4000L$", observation)
            self.assertIn("block data: 2000000$", observation)
            self.assertNotIn("block data: 5000L$", observation)

    def test_balances_reject_loss_aliases_and_malformed_queries(self):
        a = dict(pos=[1, 2, 3], path="Stored", before=8, after=4)
        b = dict(pos=[4, 5, 6], path="Body[].Data.Energy", before=2, after=6)
        for change in (dict(after=5), dict(after=7), dict(pos=a["pos"], path=a["path"]),
                       dict(path="Energy\nstop"), dict(type="short"), dict(before=True),
                       dict(pos=[0, 1]), dict(after=2**31)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.balance_checks([a, b | change])
        with self.assertRaises(ValueError):
            port_recovery.balance_checks([a | dict(after=8), b | dict(after=2)])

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
