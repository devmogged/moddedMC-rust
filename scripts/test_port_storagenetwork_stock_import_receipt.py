"""Synthetic and static-only Stock/Void receipt controls."""
from pathlib import Path
import re
import runpy
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/storagenetwork-stock-import-components-receipt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
STAGES = CHECKER["STAGES"]
SCENE = ROOT / "tests/scenarios/storagenetwork-stock-import-components.txt"


def synthetic_log(sha="A" * 64):
    def marker(name):
        return ["12:00:01 INFO [Not Secure] [Server] " + name,
                "12:00:01 INFO [Server] " + name]

    def boot(number):
        return [f"[mods] SHA256 {sha} storagenetwork.mmc",
                f"[scenario] packaged-assets-only=1 boot={number}",
                f"12:0{number}:00 INFO Started server; took 2s"]

    def named():
        return ['Barrel has the following block data: "Sharpness"',
                r'Barrel has the following block data: "{\"text\":\"Unbreaking\"}"']

    stop = "[scenario] normal-stop exit-code=0"
    lines = [
        *boot(1), "Found 5 matching item(s)", "No items were found",
        "Found 1 matching item(s)", "[bot] chat: Storage cable upgrade installed",
        *marker("ssn-stock-strict-source"), *named(), "Barrel has the following block data: []",
        *marker("ssn-stock-loose-paid"), *named(), stop,
        *boot(2), *marker("ssn-stock-loose-cold"), *named(),
        *marker("ssn-stock-void-initial"), *marker("ssn-stock-void-paid"),
        *marker("ssn-stock-void-no-loss"), "Found 1 matching item(s)",
        "[bot] chat: Storage cable upgrade installed", "No items were found",
        *marker("ssn-stock-void-unpowered"), *marker("ssn-stock-void-only-surplus"),
        *marker("ssn-stock-void-stable"), stop,
        *boot(3), *marker("ssn-stock-void-cold"), *marker("ssn-stock-first-arena-cold"), stop,
    ]
    return "\n".join(lines)


def item_path(slot, item, count, variant=None):
    value = f'Items[{{Slot:{slot}b,id:"minecraft:{item}",count:{count}'
    if variant is not None:
        value += ',components:{"minecraft:custom_data":{StockVariant:' + str(variant) + '}}'
    return value + '}]'


class StockVoidReceipt(unittest.TestCase):
    def test_three_boot_order_and_exact_named_receipts(self):
        self.assertEqual(verify(synthetic_log()), "a" * 64)
        self.assertTrue(CHECKER["name_literal"]('"Sharpness"', "Sharpness"))
        self.assertTrue(CHECKER["name_literal"](r'"{\"text\":\"Sharpness\"}"', "Sharpness"))
        self.assertFalse(CHECKER["name_literal"]('"Sharpness II"', "Sharpness"))
        self.assertFalse(CHECKER["name_literal"]('"NotSharpness"', "Sharpness"))

    def test_identical_read_only_retry_is_not_a_new_acceptance_phase(self):
        log = synthetic_log()
        repeated = log.replace("Found 1 matching item(s)", "Found 1 matching item(s)\nFound 1 matching item(s)", 1)
        pair = "12:00:01 INFO [Not Secure] [Server] ssn-stock-loose-cold\n12:00:01 INFO [Server] ssn-stock-loose-cold"
        repeated = repeated.replace(pair, pair + "\n" + pair, 1)
        repeated = repeated.replace('Barrel has the following block data: "Sharpness"',
                                    'Barrel has the following block data: "Sharpness"\n'
                                    'Barrel has the following block data: "Sharpness"', 1)
        self.assertEqual(verify(repeated), "a" * 64)
        self.assertEqual(verify(log.replace(pair, pair + "\n[bot] joined\n" + pair, 1)), "a" * 64)
        self.assertEqual(verify(log.replace(pair, pair.replace("\n", "\n[bot] joined\n"), 1)), "a" * 64)

    def test_marker_retries_cannot_hide_intervening_custody_receipts(self):
        log = synthetic_log()
        pair = ("12:00:01 INFO [Not Secure] [Server] ssn-stock-strict-source\n"
                "12:00:01 INFO [Server] ssn-stock-strict-source")
        for evidence in ('Barrel has the following block data: "Wrong state"',
                         "Found 999 matching items", "No items were found",
                         "[bot] chat: Storage cable upgrade installed"):
            for replacement in (pair + "\n" + evidence + "\n" + pair,
                                pair.replace("\n", "\n" + evidence + "\n")):
                with self.subTest(evidence=evidence, replacement=replacement), self.assertRaises(ValueError):
                    verify(log.replace(pair, replacement, 1))

    def test_refuses_mixed_or_missing_provenance_and_wrong_state_receipts(self):
        log = synthetic_log()
        examples = [
            log.replace("A" * 64, "B" * 64, 1),
            log.replace("storagenetwork.mmc", "other.mmc", 1),
            log.replace("boot=2", "boot=1", 1),
            log.replace("[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1", 1),
            log.replace("[scenario] normal-stop exit-code=0\n", "", 1),
            log.replace("12:00:01 INFO [Not Secure] [Server] ssn-stock-void-paid\n"
                        "12:00:01 INFO [Server] ssn-stock-void-paid\n", "", 1),
            log.replace("ssn-stock-void-stable", "ssn-stock-void-paid"),
            log.replace("ssn-stock-void-cold", "ssn-stock-first-arena-cold"),
            log.replace("12:00:01 INFO [Not Secure] [Server] ssn-stock-void-paid\n", "", 1),
            log.replace("12:00:01 INFO [Server] ssn-stock-void-paid\n", "", 1),
            log.replace("12:00:01 INFO [Not Secure] [Server] ssn-stock-void-paid\n"
                        "12:00:01 INFO [Server] ssn-stock-void-paid",
                        "12:00:01 INFO [Server] ssn-stock-void-paid\n"
                        "12:00:01 INFO [Not Secure] [Server] ssn-stock-void-paid", 1),
            log.replace("12:00:01 INFO [Server] ssn-stock-void-paid",
                        "12:00:01 INFO [Server] ssn-stock-void-no-loss", 1),
            log.replace("12:00:01 INFO [Server] ssn-stock-first-arena-cold\n"
                        "[scenario] normal-stop exit-code=0",
                        "[scenario] normal-stop exit-code=0\n"
                        "12:00:01 INFO [Server] ssn-stock-first-arena-cold", 1),
            log.replace('Barrel has the following block data: "Sharpness"',
                        'Barrel has the following block data: "Sharpness II"', 1),
            log.replace("Barrel has the following block data: []",
                        "Barrel has the following block data: [1]", 1),
            log.replace("Found 5 matching item(s)", "Found 4 matching item(s)", 1),
            log.replace("[Server] ssn-stock-void-no-loss\nFound 1 matching item(s)",
                        "[Server] ssn-stock-void-no-loss\nFound 2 matching item(s)", 1),
            log.replace("[bot] chat: Storage cable upgrade installed\nNo items were found",
                        "No items were found\n[bot] chat: Storage cable upgrade installed", 1),
            log + "\nmoddedmc: using local archive",
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_native_storage_failures_refuse_even_with_three_zero_exits(self):
        markers = (
            "Failed to save",
            "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:",
            "Failed flushing due regions:", "Failed syncing idle regions:",
            "Failed writing Chunk to disk ", "Failed writing region file:",
        )
        self.assertEqual(CHECKER["NATIVE_STOP_FAILURES"], markers)
        stop = "[scenario] normal-stop exit-code=0"
        pieces = synthetic_log().split(stop)
        self.assertEqual(len(pieces), 4)
        for boot in range(3):
            for marker in markers:
                for suffix in ("", " xyz"):
                    altered = pieces.copy()
                    altered[boot] += "12:04:00 ERROR " + marker + suffix + "\n"
                    with self.subTest(boot=boot, marker=marker, suffix=suffix), self.assertRaises(ValueError):
                        verify(stop.join(altered))
        self.assertEqual(verify(synthetic_log() + "\nFailed to connect to test client"), "a" * 64)
        for warning in ("Failed to flush packet for client 1: closed",
                        "Failed to flush packets for client 1: closed"):
            for boot in range(3):
                altered = pieces.copy()
                altered[boot] += "12:04:00 WARN " + warning + "\n"
                with self.subTest(boot=boot, warning=warning):
                    self.assertEqual(verify(stop.join(altered)), "a" * 64)

    def test_exact_existing_scene_stage_conditions(self):
        lines = SCENE.read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines.count("start"), 3)
        self.assertEqual(lines.count("stop"), 3)
        self.assertEqual(lines.count("bot quit"), 2)
        gates = {}
        for line in lines:
            if match := re.search(r"run say (ssn-stock-[a-z-]+)$", line):
                self.assertNotIn(match.group(1), gates)
                gates[match.group(1)] = re.findall(r"(if|unless) data block (\d+ \d+ \d+) ([^ ]+)", line)
        self.assertEqual(tuple(gates), sum(STAGES, ()))
        paper_src = "1026 100 1027"
        paper_dest = "1028 100 1025"
        self.assertEqual(gates["ssn-stock-strict-source"], [
            ("if", paper_src, item_path(0, "paper", 3, 1)),
            ("if", paper_src, item_path(1, "paper", 5, 2)),
            ("unless", paper_src, "Items[2]"),
        ])
        first_paid = [
            ("if", paper_src, item_path(0, "paper", 3, 1)),
            ("unless", paper_src, "Items[1]"),
            ("if", paper_dest, item_path(0, "paper", 5, 2)),
            ("unless", paper_dest, "Items[1]"),
        ]
        for name in ("ssn-stock-loose-paid", "ssn-stock-loose-cold", "ssn-stock-first-arena-cold"):
            self.assertEqual(gates[name], first_paid)

        src = "1050 100 1027"
        dest = "1052 100 1025"
        for name in (
            "ssn-stock-void-initial", "ssn-stock-void-paid", "ssn-stock-void-no-loss",
            "ssn-stock-void-unpowered", "ssn-stock-void-only-surplus",
            "ssn-stock-void-stable", "ssn-stock-void-cold",
        ):
            initial = name == "ssn-stock-void-initial"
            voided = name in ("ssn-stock-void-only-surplus", "ssn-stock-void-stable", "ssn-stock-void-cold")
            expected = [
                ("if", src, item_path(0, "diamond", 7 if initial else 3 if voided else 5, 47)),
                ("unless", src, "Items[{Slot:1b}]") if voided else ("if", src, item_path(1, "diamond", 5, 48)),
                ("if", src, item_path(2, "emerald", 4, 49)),
                ("unless", src, "Items[2]" if voided else "Items[3]"),
                ("if", dest, item_path(0, "diamond", 62 if initial else 64, 47)),
                ("if", dest, item_path(1, "diamond", 64, 48)),
                *(("if", dest, item_path(slot, "cobblestone", 64)) for slot in range(2, 9)),
                ("unless", dest, "Items[9]"),
            ]
            self.assertEqual(gates[name], expected)
        self.assertEqual(lines.count("cmd setblock 1049 100 1026 minecraft:redstone_block"), 2)
        self.assertEqual(lines.count("cmd setblock 1049 100 1026 minecraft:air"), 1)
        self.assertEqual(sum("&& clear tester storagenetwork:void_upgrade 0" in line for line in lines), 2)
        self.assertEqual(sum("&& data get block " in line and ".components.\"minecraft:custom_name\"" in line
                             for line in lines), 6)


if __name__ == "__main__":
    unittest.main()
