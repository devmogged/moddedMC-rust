"""Synthetic-only receipt and scene-source tests for the rune duplication gate."""
import hashlib
import re
from pathlib import Path
import runpy
import stat
import tempfile
from types import SimpleNamespace
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-rune-duplication-gates"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
CASES = CHECKER["CASES"]
verify = CHECKER["verify"]
verify_all = CHECKER["verify_all"]
RECIPES = CHECKER["RECIPES"]
ADVANCES = CHECKER["ADVANCES"]
TEMPLATE = CHECKER["TEMPLATE"]
STEMS = {"DEFAULT": "default", "NO_CORUNDUM": "no-corundum", "RUNES_OFF": "runes-off"}


def synthetic_log(mode, sha="a" * 64):
    runes, corundum = CASES[mode]

    def marker(name):
        return "[Server] RD_" + name

    def boot(number):
        return [
            f"[mods] SHA256 {sha} quark.mmc",
            f"[scenario] packaged-assets-only=1 boot={number}",
            *([f"moddedmc: registered content item {TEMPLATE}"] if runes else []),
            f"12:0{number}:00 INFO Started server; took 2s",
        ]

    def admissions(lead):
        lines = []
        for index, route in enumerate(("NORMAL", "ALTERNATE")):
            enabled = runes and (corundum if index == 0 else not corundum)
            lines.extend([
                "Unlocked 1 recipe(s) for tester" if enabled else f"Unknown recipe '{RECIPES[index]}'",
                marker(lead + route + "_RECIPE"),
            ])
            if not enabled:
                lines.append(f"Unknown advancement '{ADVANCES[index]}'")
            lines.append(marker(lead + route + "_ADV"))
        if not runes:
            lines.append(f"Unknown item '{TEMPLATE}'")
        lines.append(marker(lead + "ITEM"))
        return lines

    def counts(values):
        return [f"Found {n} matching item(s) on player tester" if n
                else "No items were found on player tester" for n in values]

    lines = [
        *boot(1), marker(mode + "_READY"), *admissions(""),
        marker("REFUSE_BEGIN"), *counts((7, 1, 1)), marker("REFUSE_END"),
    ]
    if runes:
        lines.extend([marker("PAID_BEGIN"), *counts((0, 0, 2)), marker("PAID_END")])
    lines.extend([
        "Saved the game", "[scenario] normal-stop exit-code=0", *boot(2),
        marker("COLD_BEGIN"), *admissions("COLD_"),
        *counts((0, 0, 2) if runes else (7, 1, 1)), marker("COLD_END"),
        "[scenario] normal-stop exit-code=0",
    ])
    return "\n".join(lines) + "\n"


class RuneDuplicationReceipt(unittest.TestCase):
    def test_three_distinct_gate_receipts_and_wrong_cases(self):
        for mode in CASES:
            with self.subTest(mode=mode):
                self.assertEqual(verify(synthetic_log(mode), mode), "a" * 64)
                for other in CASES.keys() - {mode}:
                    with self.assertRaises(ValueError):
                        verify(synthetic_log(mode), other)
        self.assertEqual(RECIPES, (
            "quark:tools/crafting/rune_duplication",
            "quark:tools/crafting/rune_duplication_no_corundum",
        ))
        self.assertEqual(ADVANCES, (
            "quark:recipes/tools/tools/crafting/rune_duplication",
            "quark:recipes/tools/tools/crafting/rune_duplication_no_corundum",
        ))

    def test_reject_missing_mixed_count_and_wrong_named_admission(self):
        good = synthetic_log("DEFAULT")
        refused = synthetic_log("RUNES_OFF")
        for log, mode in (
            (good.replace("RD_NORMAL_ADV", "RD_ALTERNATE_ADV", 1), "DEFAULT"),
            (good.replace("Unlocked 1 recipe(s)", "Unlocked 2 recipe(s)", 1), "DEFAULT"),
            (good.replace("Unlocked 1 recipe(s) for tester", "Unlocked 1 recipe(s) for other", 1), "DEFAULT"),
            (good.replace(f"Unknown recipe '{RECIPES[1]}'", f"Unknown recipe '{RECIPES[0]}'", 1), "DEFAULT"),
            (good.replace(f"Unknown advancement '{ADVANCES[1]}'", f"Unknown advancement '{ADVANCES[1]}_extra'", 1), "DEFAULT"),
            (good.replace("Found 7 matching", "Found 6 matching", 1), "DEFAULT"),
            (good.replace("Found 2 matching item(s) on player tester", "Found 2 matching item(s) on player other", 1), "DEFAULT"),
            (good.replace("[Server] RD_PAID_END",
                          "Found 2 matching item(s) on player tester\n[Server] RD_PAID_END", 1), "DEFAULT"),
            (good.replace("Found 2 matching item(s) on player tester\n[Server] RD_COLD_END",
                          "Found 1 matching item(s) on player tester\n[Server] RD_COLD_END"), "DEFAULT"),
            (good.replace("Saved the game\n", "", 1), "DEFAULT"),
            (good.replace("normal-stop exit-code=0", "normal-stop exit-code=1", 1), "DEFAULT"),
            (good.replace(f"[mods] SHA256 {'a' * 64}", f"[mods] SHA256 {'b' * 64}", 1), "DEFAULT"),
            (good.replace(f"moddedmc: registered content item {TEMPLATE}\n", "", 1), "DEFAULT"),
            (refused.replace(f"Unknown item '{TEMPLATE}'", f"Unknown item '{TEMPLATE}_extra'", 1), "RUNES_OFF"),
            (refused.replace("packaged-assets-only=1 boot=1\n",
                             f"packaged-assets-only=1 boot=1\nmoddedmc: registered content item {TEMPLATE}\n", 1), "RUNES_OFF"),
        ):
            with self.subTest(mode=mode, sample=log[:100]):
                with self.assertRaises(ValueError):
                    verify(log, mode)

    def test_actual_native_failure_markers_refuse_both_boots(self):
        good = synthetic_log("DEFAULT")
        for failure in (
            "Failed to save dimension during shutdown",
            "Failed to save maps during shutdown",
            "Failed to save level.dat",
            "Failed to join map save task during shutdown",
            "Failed flushing chunk data",
            "Failed flushing entity data",
            "Failed flushing due regions",
            "Failed syncing idle regions",
            "Failed writing Chunk to disk",
            "Failed writing region file",
            "[bot] error",
            "thread panicked",
        ):
            for epoch in ("Saved the game", "[Server] RD_COLD_END"):
                with self.subTest(failure=failure, epoch=epoch):
                    with self.assertRaisesRegex(ValueError, "failure"):
                        verify(good.replace(epoch, epoch + "\n[ERROR] " + failure, 1), "DEFAULT")
        self.assertEqual(verify(good + "Failed to flush packets for client 1\n", "DEFAULT"), "a" * 64)

    def test_only_normal_quark_trapped_chest_registration_is_accepted(self):
        good = synthetic_log("DEFAULT")
        registration = "12:34:56  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        bad = (
            "module trapped",
            registration + ": module trapped",
            "module trapped; " + registration,
            registration.replace("INFO", "ERROR"),
            registration.replace("quark:", "other:"),
            registration.replace("_chest ", "_chestplate "),
            registration.replace("24 states", "12 states"),
            "failed to register " + registration,
            "thread panicked; " + registration,
            "[bot] error: " + registration,
        )
        self.assertEqual(verify(good + registration + "\n", "DEFAULT"), "a" * 64)
        for stem in STEMS.values():
            scene = (ROOT / f"tests/scenarios/quark-rune-duplication-{stem}.txt").read_text().splitlines()
            guard = re.compile(next(line.removeprefix("reject-log ") for line in scene
                                    if line.startswith("reject-log (?i)panicked")))
            self.assertIsNone(guard.search(registration))
            for message in bad:
                with self.subTest(stem=stem, message=message):
                    self.assertIsNotNone(guard.search(message))
                    with self.assertRaisesRegex(ValueError, "failure"):
                        verify(good + message + "\n", "DEFAULT")

    def test_exact_copied_config_bytes_and_matching_packages(self):
        with tempfile.TemporaryDirectory() as temporary:
            runs = []
            inert_package = b"owned inert package bytes, not a real archive"
            sha = hashlib.sha256(inert_package).hexdigest()
            for mode, flags in CASES.items():
                run = Path(temporary) / mode
                directory = run / "config/quark"
                directory.mkdir(parents=True)
                for name, enabled in zip(("color-runes.json", "corundum.json"), flags):
                    (directory / name).write_bytes(
                        (FIXTURE / ("enabled.json" if enabled else "disabled.json")).read_bytes())
                (run / "mods").mkdir()
                (run / "mods/quark.mmc").write_bytes(inert_package)
                # Host-created cache contents are opaque and never traversed.
                cache = run / "mods/.cache"
                cache.mkdir()
                (cache / "inert-cache-member").write_bytes(b"ignored native cache")
                (run / "scenario.log").write_text(synthetic_log(mode, sha), encoding="utf-8")
                runs.append(run)
            self.assertEqual(verify_all(*runs), sha)
            with self.assertRaisesRegex(ValueError, "distinct"):
                verify_all(runs[0], runs[0], runs[2])
            wrong = runs[1] / "config/quark/corundum.json"
            wrong.write_bytes((FIXTURE / "enabled.json").read_bytes())
            with self.assertRaisesRegex(ValueError, "config|bytes"):
                verify_all(*runs)
            wrong.write_bytes((FIXTURE / "disabled.json").read_bytes())
            cache = runs[2] / "mods/.cache"
            (cache / "inert-cache-member").unlink()
            cache.rmdir()
            self.assertEqual(verify_all(*runs), sha)
            # An actual file with the reserved name is not an ordinary cache.
            cache.write_bytes(b"unexpected file")
            with self.assertRaisesRegex(ValueError, "invalid retained native cache"):
                verify_all(*runs)
            cache.unlink()
            cache.mkdir()
            extra = runs[2] / "mods/extra.mmc"
            extra.write_bytes(b"inert wrong file")
            with self.assertRaisesRegex(ValueError, "package selection"):
                verify_all(*runs)
            extra.unlink()
            changed = b"other inert retained bytes"
            (runs[2] / "mods/quark.mmc").write_bytes(changed)
            with self.assertRaisesRegex(ValueError, "retained package SHA-256"):
                verify_all(*runs)
            changed_sha = hashlib.sha256(changed).hexdigest()
            (runs[2] / "scenario.log").write_text(synthetic_log("RUNES_OFF", changed_sha), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "same matched package"):
                verify_all(*runs)

    def test_cache_whitelist_refuses_link_and_reparse_metadata_without_following(self):
        ordinary = CHECKER["ordinary_entry"]
        self.assertTrue(ordinary(SimpleNamespace(st_mode=stat.S_IFDIR), directory=True))
        self.assertTrue(ordinary(SimpleNamespace(st_mode=stat.S_IFREG), directory=False))
        self.assertFalse(ordinary(SimpleNamespace(st_mode=stat.S_IFREG), directory=True))
        self.assertFalse(ordinary(SimpleNamespace(st_mode=stat.S_IFLNK), directory=True))
        self.assertFalse(ordinary(SimpleNamespace(st_mode=stat.S_IFLNK), directory=False))
        for mode, directory in ((stat.S_IFDIR, True), (stat.S_IFREG, False)):
            metadata = SimpleNamespace(
                st_mode=mode, st_file_attributes=stat.FILE_ATTRIBUTE_REPARSE_POINT)
            self.assertFalse(ordinary(metadata, directory=directory))

    def test_actual_scene_scope_and_exact_read_only_cold_matrix(self):
        for mode, stem in STEMS.items():
            with self.subTest(mode=mode):
                runes, corundum = CASES[mode]
                lines = (ROOT / f"tests/scenarios/quark-rune-duplication-{stem}.txt").read_text().splitlines()
                self.assertEqual(lines.count("start"), 2)
                self.assertEqual(lines.count("stop"), 2)
                self.assertEqual(lines.count("cmd save-all flush"), 1)
                for file, enabled in zip(("color-runes.json", "corundum.json"), (runes, corundum)):
                    self.assertIn(
                        f"config-file ../fixtures/quark-rune-duplication-gates/"
                        f"{'enabled.json' if enabled else 'disabled.json'} quark/{file}", lines)
                self.assertEqual([line.removeprefix("cmd recipe give tester ")
                                  for line in lines if line.startswith("cmd recipe give tester ")],
                                 list(RECIPES) * 2)
                self.assertEqual([line.removeprefix("cmd advancement grant tester only ")
                                  for line in lines if line.startswith("cmd advancement grant tester only ")],
                                 list(ADVANCES) * 2)
                for index, advancement in enumerate(ADVANCES):
                    selected = runes and (corundum if index == 0 else not corundum)
                    self.assertEqual(sum(f"advancements={{{advancement}=true}}" in line for line in lines),
                                     2 if selected else 0)
                self.assertEqual(lines.count(f"expect registered content item {TEMPLATE}$"), 2 if runes else 0)
                self.assertEqual(lines.count(f"cmd item replace entity tester hotbar.8 with {TEMPLATE}"),
                                 0 if runes else 2)
                closes = [i for i, line in enumerate(lines) if line == "bot inventory-close"]
                self.assertEqual(len(closes), 2 if runes else 1)
                for i, stage in zip(closes, ("REFUSE", "PAID")):
                    self.assertEqual(lines[i + 1], r"await 15 \[bot\] did: inventory-close")
                    fence, count_query = lines[i + 3:i + 5]
                    original = next(s for s in lines[i + 5:] if s.endswith(f"run say RD_{stage}_END"))
                    conditions = original.split(" && ", 1)[1].rsplit(" run say ", 1)[0]
                    self.assertTrue(fence.startswith("await-cmd 15 "))
                    self.assertTrue(fence.endswith(f" && {conditions} run say RUNE_CUSTODY_{stage}"))
                    self.assertTrue(count_query.startswith("cmd clear tester ") and count_query.endswith(" 0"))
                self.assertEqual(lines.count("bot inventory-click 0 shift-left"), 2 if runes else 1)
                self.assertEqual(lines.count(f"bot expect inventory-within 5 slot 0 {TEMPLATE} 2"),
                                 int(runes))
                for slot in (1, 3, 4, 6, 7, 8, 9):
                    self.assertEqual(lines.count(f"bot inventory-click {slot} right"), 2 if runes else 1)
                self.assertEqual(lines.count("bot inventory-click 2 left"), 2 if runes else 1)
                self.assertEqual(lines.count("bot inventory-click 5 left"), 2 if runes else 1)
                self.assertTrue(any("RuneWitness:31" in line and line.endswith("run say RD_REFUSE_END")
                                    for line in lines))
                self.assertEqual(sum("RuneWitness:47" in line and line.endswith("run say RD_PAID_END")
                                     for line in lines), int(runes))
                cold = lines[lines.index("cmd say RD_COLD_BEGIN"):]
                self.assertFalse(any(line == "cmd clear tester" for line in cold))
                self.assertTrue(all(line.endswith(" 0") for line in cold
                                    if line.startswith("cmd clear tester ")))
                self.assertEqual(sum(line.startswith("cmd item replace") for line in cold), int(not runes))
                self.assertTrue(any(("RuneWitness:47" if runes else "RuneWitness:31") in line
                                    and line.endswith("run say RD_COLD_END") for line in cold))
                self.assertEqual(lines[-3], "stop")
                self.assertTrue(all(line.startswith("reject-log ") for line in lines[-2:]))
