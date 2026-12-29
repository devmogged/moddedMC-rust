"""Synthetic-only verifier controls for the opt-in Quark anvil row fixture."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-anvil-row-arity"
SCENE = ROOT / "tests/scenarios/quark-anvil-row-arity.txt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_run = CHECKER["verify_run"]

START = [
    (0, "diamond_pickaxe", 11, 800),
    (1, "emerald", 12, None),
    (2, "diamond", 13, None),
    (3, "netherite_pickaxe", 14, 800),
    (4, "amethyst_shard", 15, None),
]
PAID_FIRST = [
    (1, "emerald", 12, None),
    (3, "netherite_pickaxe", 14, 800),
    (4, "amethyst_shard", 15, None),
    (8, "diamond_pickaxe", 11, 410),
]
PREVIEW_FIRST = [entry for entry in PAID_FIRST if entry[1] != "netherite_pickaxe"]
PAID_LAST = [
    (1, "emerald", 12, None),
    (7, "netherite_pickaxe", 14, 293),
    (8, "diamond_pickaxe", 11, 410),
]


def raw_inventory(entries):
    items = []
    for slot, item, marker, damage in entries:
        components = f"minecraft:custom_data: {{RowProof: {marker}}}"
        if damage is not None:
            components += f", minecraft:damage: {damage}"
            if damage != 800:
                components += ", minecraft:repair_cost: 1"
        items.append(f'{{Slot: {slot}b, components: {{{components}}}, '
                     f'count: 1, id: "minecraft:{item}"}}')
    return "tester has the following entity data: [" + ", ".join(items) + "]"


def synthetic_log():
    sha = "A" * 64
    lines = [f"[mods] SHA256 {sha} quark.mmc", "[scenario] packaged-assets-only=1 boot=1",
             "12:00:00 INFO Started server; took 2s"]
    for name, items, xp, damages in (
        ("READY", START, 10, ()),
        ("REFUSED", START, 10, ()),
        ("VANILLA_PAID", PAID_FIRST, 9, (410,)),
        ("TRAILING_FIRST", PREVIEW_FIRST, 9, ()),
        ("TRAILING_PAID", PAID_LAST, 8, (293,)),
        ("COLD", PAID_LAST, 8, (410, 293)),
    ):
        if name == "COLD":
            lines.extend(["Saved the game", "[scenario] normal-stop exit-code=0",
                          f"[mods] SHA256 {sha} quark.mmc",
                          "[scenario] packaged-assets-only=1 boot=2",
                          "12:01:00 INFO Started server; took 1s"])
        lines.append("[Server] ANVIL_ROW_" + name)
        lines.append(raw_inventory(items))
        lines.extend(f"tester has the following entity data: {n}" for n in damages)
        lines.append(f"tester has {xp} experience levels")
    lines.append("[scenario] normal-stop exit-code=0")
    return "\n".join(lines)


class QuarkAnvilRowArityReceiptTests(unittest.TestCase):
    def test_complete_inventory_and_payment_receipts(self):
        good = synthetic_log()
        self.assertEqual(verify(good), "a" * 64)
        repeated = good.replace(raw_inventory(START), raw_inventory(START) + "\n" +
                                raw_inventory(START))
        self.assertEqual(verify(repeated), "a" * 64)

    def test_reject_wrong_or_incomplete_inventory(self):
        good = synthetic_log()
        duplicate = PAID_LAST + [(6, "emerald", 12, None)]
        wrong = PAID_LAST + [(5, "diamond", 13, None)]
        for changed in (
            good.replace(raw_inventory(PAID_LAST), raw_inventory(duplicate), 1),
            good.replace(raw_inventory(PAID_LAST), raw_inventory(wrong), 1),
            good.replace(raw_inventory(PAID_FIRST), raw_inventory(START), 1),
            good.replace("RowProof: 12", "RowProof: 99", 1),
            good.replace("count: 1", "count: 2", 1),
            good.replace(raw_inventory(START), "tester has the following entity data: [<...>]", 1),
            good.replace(raw_inventory(START) + "\n", "", 1),
        ):
            with self.subTest(log=changed[:140]), self.assertRaises(ValueError):
                verify(changed)

    def test_reject_bad_boot_order_or_payment(self):
        good = synthetic_log()
        for changed in (
            good.replace("[Server] ANVIL_ROW_REFUSED\n", "", 1),
            good.replace("tester has 10 experience levels", "tester has 9 experience levels", 1),
            good.replace("tester has the following entity data: 293\n", "", 1),
            good.replace("Saved the game\n", "", 1),
            good.replace("[scenario] normal-stop exit-code=0",
                         "[scenario] normal-stop exit-code=1", 1),
            good.replace("A" * 64 + " quark.mmc\n[scenario] packaged-assets-only=1 boot=2",
                         "B" * 64 + " quark.mmc\n[scenario] packaged-assets-only=1 boot=2"),
            good + "\nmoddedmc: using local JAR",
        ):
            with self.subTest(log=changed[:140]), self.assertRaises(ValueError):
                verify(changed)

    def test_reject_native_stop_failure_in_either_boot(self):
        good = synthetic_log()
        for failure in (
            "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
            "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:",
            "Failed flushing due regions:", "Failed syncing idle regions:",
            "Failed writing Chunk to disk ", "Failed writing region file:",
        ):
            for stop_index in (0, 1):
                parts = good.split("[scenario] normal-stop exit-code=0")
                parts[stop_index] += f"12:00:59 ERROR {failure} fixture\n"
                changed = "[scenario] normal-stop exit-code=0".join(parts)
                with self.subTest(failure=failure, boot=stop_index + 1), self.assertRaises(ValueError):
                    verify(changed)

    def test_exact_staged_configuration(self):
        data = (FIXTURE / "diamond-repair.json").read_bytes()
        self.assertEqual(json.loads(data), {
            "repairItemChanges": [
                "diamond_pickaxe=emerald,minecraft:amethyst_shard=invalid",
                "netherite_pickaxe=emerald,minecraft:amethyst_shard==",
            ]
        })
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            (run / "config/quark").mkdir(parents=True)
            config = run / "config/quark/diamond-repair.json"
            config.write_bytes(data)
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run), "a" * 64)
            config.write_bytes(data + b"\n")
            with self.assertRaises(ValueError):
                verify_run(run)

    def test_scene_uses_real_slot_sequence_and_never_reseeds(self):
        lines = SCENE.read_text(encoding="utf-8").splitlines()
        marked = [i for i, line in enumerate(lines) if "run say ANVIL_ROW_" in line]
        self.assertEqual([lines[i].split("run say ")[1] for i in marked], [
            "ANVIL_ROW_READY", "ANVIL_ROW_REFUSED", "ANVIL_ROW_VANILLA_PAID",
            "ANVIL_ROW_TRAILING_FIRST", "ANVIL_ROW_TRAILING_PAID", "ANVIL_ROW_COLD",
        ])
        self.assertEqual(sum(line.startswith("cmd item replace entity tester hotbar.")
                             for line in lines[:marked[0]]), 5)
        self.assertFalse(any(line.startswith("cmd item replace") for line in lines[marked[0]:]))
        self.assertEqual(lines.count("start"), 2)
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(lines.count("cmd save-all flush"), 1)
        self.assertEqual(lines.count("bot inventory-click 2 shift-left"), 2)
        self.assertEqual(sum(line.endswith(" && data get entity tester Inventory")
                             for line in lines), 6)
        self.assertEqual([line.split("tester has ")[1].split(" ")[0] for line in lines
                          if line.endswith("&& experience query tester levels")],
                         ["10", "10", "9", "9", "8", "8"])

        refused = lines[marked[0]:marked[1]]
        self.assertIn("bot inventory-click 31 shift-left", refused)
        self.assertIn("bot expect slot 2 minecraft:air 0", refused)
        self.assertIn("bot inventory-click 0 left", refused)
        self.assertIn("bot inventory-click 30 left", refused)
        self.assertNotIn("bot inventory-click 2 shift-left", refused)
        self.assertIn("bot inventory-click 32 shift-left", lines[marked[1]:marked[2]])
        first_preview = lines[marked[2]:marked[3]]
        self.assertIn("bot inventory-click 31 shift-left", first_preview)
        self.assertIn("bot expect inventory-within 5 slot 2 minecraft:netherite_pickaxe 1",
                      first_preview)
        self.assertNotIn("bot inventory-click 2 shift-left", first_preview)
        self.assertIn("bot inventory-click 34 shift-left", lines[marked[3]:marked[4]])
        self.assertIn('id:"minecraft:diamond_pickaxe",count:1', lines[marked[5]])
        self.assertIn('id:"minecraft:netherite_pickaxe",count:1', lines[marked[5]])
        self.assertIn('unless data entity tester Inventory[{id:"minecraft:diamond"}]', lines[marked[5]])
        self.assertIn('unless data entity tester Inventory[{id:"minecraft:amethyst_shard"}]', lines[marked[5]])


if __name__ == "__main__":
    unittest.main()
