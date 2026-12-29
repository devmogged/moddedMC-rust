"""Synthetic receipt and static authored-scene tests: no game or downloads."""
from pathlib import Path
import json
import runpy
import tempfile
import unittest

import fast_scenario

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-rune-chest-pools"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
ARMS, CELLS, PACK_FILES = (CHECKER[key] for key in ("ARMS", "CELLS", "PACK_FILES"))
verify, verify_all = CHECKER["verify"], CHECKER["verify_all"]
readouts, sentinel, table = (CHECKER[key] for key in ("readouts", "sentinel", "table"))
STOP_FAILURES = CHECKER["STOP_FAILURES"]


def synthetic_log(arm, sha="A" * 64):
    prefix = f"QRL_{arm.upper()}"
    lines = [
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        f"[Server] {prefix}_PENDING",
    ]
    for phase in ("", "COLD_"):
        if phase:
            lines.extend([
                "Saved the game", "[scenario] normal-stop exit-code=0",
                f"[mods] SHA256 {sha} quark.mmc",
                "[scenario] packaged-assets-only=1 boot=2",
                "12:02:00 INFO Started server; took 2s",
            ])
        for cell in CELLS:
            stage = f"{prefix}_{phase}{cell[0]}"
            lines.append(f"[Server] {stage}_BEGIN")
            lines.extend(f"{pos} has the following block data: {value}"
                         for pos, value in readouts(arm, cell))
            lines.append(f"[Server] {stage}_END")
    lines.append("[scenario] normal-stop exit-code=0")
    return "\n".join(lines)


def stage_owned_synthetic(run, arm, sha="A" * 64):
    config = run / "config/quark"
    config.mkdir(parents=True)
    for source, dest in ((f"{arm}.json", "color-runes.json"),
                         ("ancient-tomes-disabled.json", "ancient-tomes.json")):
        (config / dest).write_bytes((FIXTURE / "configs" / source).read_bytes())
    staged = run / "world/datapacks/quark-rune-pool-proof"
    for rel in PACK_FILES:
        target = staged / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes((FIXTURE / "datapack" / rel).read_bytes())
    (run / "scenario.log").write_text(synthetic_log(arm, sha), encoding="utf-8")


class RunePoolReceiptTest(unittest.TestCase):

    def test_registered_trapped_chest_is_not_a_runtime_trap(self):
        normal = "12:20:46  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        failures = (
            "runtime trapped",
            "ERROR quoted: " + normal,
            "12:34:56 ERROR " + normal,
            " " + normal, normal + " ",
            normal.replace("INFO", "info"), normal.replace("acacia", "Acacia"),
            "trapped before " + normal,
            normal + " trapped after",
            normal.replace("INFO", "ERROR"),
            normal.replace("quark:", "other:"),
            normal.replace("_chest ", "_chestplate "),
            normal.replace("24 states", "23 states"),
            "native code panicked",
            "quark failed to register",
            "[bot] error",
            "carrier slots exhausted",
        )
        checker = CHECKER["FORBIDDEN"]
        for path in (
            "tests/scenarios/quark-rune-chest-pools-default.txt",
            "tests/scenarios/quark-rune-chest-pools-disabled.txt",
            "tests/scenarios/quark-rune-chest-pools-selective.txt",
        ):
            lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
            guards = [line[len("reject-log (?i)"):] for line in lines
                      if line.startswith("reject-log (?i)") and "panicked" in line]
            self.assertEqual(guards, [checker.pattern], path)
        self.assertIsNone(checker.search(normal))
        for failure in failures:
            with self.subTest(failure=failure):
                self.assertIsNotNone(checker.search(failure))
                with self.assertRaisesRegex(ValueError, "server, bot or stop failure"):
                    verify(synthetic_log("default") + "\n" + failure, "default")

    def test_exact_three_arm_outcomes(self):
        expected = {
            "default": ["DUNGEON", "NETHER", "JUNGLE", "DESERT"],
            "selective": ["JUNGLE", "DESERT"],
            "disabled": [],
        }
        for arm, active in expected.items():
            self.assertEqual(verify(synthetic_log(arm), arm), {
                "arm": arm, "packageSha256": "a" * 64, "runeTables": active,
                "markedSentinels": 5, "boots": 2,
            })

    def test_refuses_wrong_identity_count_cold_sentinel_and_mixed_arm(self):
        arm = "default"
        log = synthetic_log(arm)
        exact = '128, 151, 132 has the following block data: "quark:smithing_template_rune"'
        count = "128, 151, 132 has the following block data: 1"
        cold = '140, 151, 132 has the following block data: "dot_rune_pool_control"'
        for bad in (
            log.replace(exact, exact.replace("quark:smithing_template_rune", "minecraft:paper"), 1),
            log.replace(count, count + "b", 1),
            log.replace(exact, exact + "\n" + exact, 1),
            log.replace(exact + "\n", "", 1),
            log.rsplit(cold, 1)[0] + cold.replace("control", "jungle_temple") + log.rsplit(cold, 1)[1],
            log.replace("QRL_DEFAULT_PENDING", "QRL_SELECTIVE_PENDING"),
            log.replace("QRL_DEFAULT_COLD_DUNGEON_BEGIN", "QRL_DEFAULT_DUNGEON_BEGIN"),
            log.replace("Saved the game\n", ""),
            log.replace("boot=2", "boot=1"),
            log.replace("exit-code=0", "exit-code=1", 1),
            log.rsplit("[scenario] normal-stop exit-code=0", 1)[0],
            log.replace(f"Saved the game\n[scenario] normal-stop exit-code=0\n[mods] SHA256 {'A' * 64}",
                        f"Saved the game\n[scenario] normal-stop exit-code=0\n[mods] SHA256 {'B' * 64}"),
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad, arm)
        with self.assertRaises(ValueError):
            verify(synthetic_log("disabled"), "selective")

    def test_refuses_all_native_stop_failures_in_either_boot(self):
        log = synthetic_log("selective")
        normal = "[scenario] normal-stop exit-code=0"
        for bad in (*STOP_FAILURES, "thread panicked at worker", "[bot] error: quit failed"):
            for epoch in (0, 1):
                lines = log.splitlines()
                stop = [i for i, line in enumerate(lines) if line == normal][epoch]
                lines.insert(stop, bad)
                with self.subTest(bad=bad, epoch=epoch), self.assertRaises(ValueError):
                    verify("\n".join(lines), "selective")

    def test_three_distinct_runs_exact_config_pack_and_shared_package(self):
        with tempfile.TemporaryDirectory() as folder:
            runs = {arm: Path(folder) / arm for arm in ARMS}
            for arm, run in runs.items():
                stage_owned_synthetic(run, arm)
            self.assertEqual(set(verify_all(runs)), set(ARMS))
            with self.assertRaisesRegex(ValueError, "distinct"):
                verify_all({**runs, "disabled": runs["default"]})
            path = runs["selective"] / "config/quark/ancient-tomes.json"
            expected = path.read_bytes()
            path.write_bytes(b'{"enabled":true}')
            with self.assertRaisesRegex(ValueError, "ancient-tomes config"):
                verify_all(runs)
            path.write_bytes(expected)
            path = runs["default"] / "world/datapacks/quark-rune-pool-proof" / PACK_FILES[1]
            expected = path.read_bytes()
            path.write_bytes(expected + b"\n")
            with self.assertRaisesRegex(ValueError, "datapack bytes"):
                verify_all(runs)
            path.write_bytes(expected)
            (runs["disabled"] / "scenario.log").write_text(
                synthetic_log("disabled", "C" * 64), encoding="utf-8"
            )
            with self.assertRaisesRegex(ValueError, "same exact package"):
                verify_all(runs)

    def test_authored_tables_use_fixed_named_sentinels_and_only_authored_pool_shapes(self):
        self.assertEqual(len(set(sentinel(name) for _, name, _ in CELLS)), 5)
        self.assertEqual(tuple(Path(rel).stem for rel in PACK_FILES[1:]), (
            "simple_dungeon", "nether_bridge", "jungle_temple", "desert_pyramid",
            "dot_fixture_rune_control",
        ))
        for _, name, _ in CELLS:
            rel = f"data/minecraft/loot_table/chests/{name}.json"
            value = json.loads((FIXTURE / "datapack" / rel).read_bytes())
            self.assertEqual(value, table(name))
            self.assertEqual(value["pools"][0]["entries"][0]["weight"], 0)
            self.assertEqual(value["pools"][1]["entries"][0]["functions"][0]["target"], "item_name")
        self.assertEqual(json.loads((FIXTURE / "configs/ancient-tomes-disabled.json").read_bytes()),
                         {"enabled": False})

    def test_scenes_keep_conditional_identity_cardinality_and_raw_readouts(self):
        for arm, (config, active) in ARMS.items():
            scene = ROOT / f"tests/scenarios/quark-rune-chest-pools-{arm}.txt"
            lines, _ = fast_scenario.read_strict_scenario(scene)
            prefix = f"QRL_{arm.upper()}"
            self.assertEqual(lines.count("start"), 2)
            self.assertEqual(lines.count("stop"), 2)
            self.assertEqual(lines.count("botstart tester"), 1)
            self.assertEqual(sum(line.startswith("cmd setblock ") for line in lines), 5)
            self.assertEqual(sum(line.startswith("bot use ") for line in lines), 5)
            self.assertFalse(any("inventory-click" in line or "cmd item replace" in line
                                 or "cmd data merge" in line for line in lines))
            self.assertEqual(fast_scenario._trailing_reject_start(lines), len(lines) - 2)
            self.assertIn("config-file ../fixtures/quark-rune-chest-pools/configs/"
                          "ancient-tomes-disabled.json quark/ancient-tomes.json", lines)
            self.assertEqual(json.loads((FIXTURE / f"configs/{arm}.json").read_bytes()), config)
            pending = next(line for line in lines if line.endswith(f"run say {prefix}_PENDING"))
            for i, cell in enumerate(CELLS):
                stage, name, x = cell
                self.assertIn(f'LootTable:"minecraft:chests/{name}",LootTableSeed:{i + 1}L', pending)
                self.assertEqual(lines.count(f"bot use {x} 151 132 north"), 1)
                for phase in ("", "COLD_"):
                    stage_name = f"{prefix}_{phase}{stage}"
                    begin = next(i for i, line in enumerate(lines)
                                 if line.endswith(f"run say {stage_name}_BEGIN"))
                    end = lines.index(f"cmd say {stage_name}_END")
                    line = lines[begin]
                    self.assertIn(f"unless data block {x} 151 132 LootTable", line)
                    self.assertIn(f'components:{{"minecraft:item_name":{{translate:"{sentinel(name)}"}}}}', line)
                    count = 2 if stage in active else 1
                    self.assertIn(f"if data block {x} 151 132 Items[{count - 1}]", line)
                    self.assertIn(f"unless data block {x} 151 132 Items[{count}]", line)
                    condition = "if" if stage in active else "unless"
                    self.assertIn(f'{condition} data block {x} 151 132 Items[{{id:"quark:smithing_template_rune"', line)
                    observed = [item for item in lines[begin + 1:end] if item.startswith("await ")]
                    expected = readouts(arm, cell)
                    self.assertEqual(len(observed), len(expected))
                    for assertion, (pos, value) in zip(observed, expected):
                        _, _, _, _, regexes = fast_scenario.parse_assertion("await", assertion.split(None, 1)[1])
                        self.assertTrue(regexes[0].fullmatch(f"{pos} has the following block data: {value}"))
            cold_start = [i for i, line in enumerate(lines) if line == "start"][1]
            self.assertFalse(any(line.startswith(("cmd setblock ", "bot use ", "cmd fill "))
                                 for line in lines[cold_start:]))


if __name__ == "__main__":
    unittest.main()
