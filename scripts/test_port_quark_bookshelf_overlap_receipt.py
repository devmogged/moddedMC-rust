"""Inert archive and invented log/source controls for a future bookshelf presence test."""
import hashlib
import json
from pathlib import Path
import runpy
import stat
import tempfile
from types import SimpleNamespace
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-bookshelf-overlap-gates"
SENTINEL_SOURCE = ROOT / "tests/fixtures/quark-bookshelf-overlap-sentinel"
CHECK = runpy.run_path(str(FIXTURE / "verify.py"))
PACK = runpy.run_path(str(SENTINEL_SOURCE / "pack.py"))
CASES = CHECK["CASES"]
QUARK = CHECK["QUARK"]
SENTINEL = CHECK["SENTINEL"]
VARIANTS = CHECK["VANILLA_VARIANTS"]
WOODSET = CHECK["WOODSET"]
RECIPES = CHECK["RECIPES"]
verify = CHECK["verify"]
verify_all = CHECK["verify_all"]
SUFFIXES = {"NO_OVERLAP": "no-overlap", "OVERLAP": "overlap", "OVERRIDE": "override", "DISABLED": "disabled"}


def synthetic_log(mode, quark_sha="a" * 64, sentinel_sha="b" * 64):
    _, _, with_overlap, variants, woodset = CASES[mode]

    def marker(name):
        return "[Server] BS_" + name

    def boot(number):
        return [
            f"[mods] SHA256 {quark_sha} {QUARK}",
            *([f"[mods] SHA256 {sentinel_sha} {SENTINEL}"] if with_overlap else []),
            f"[scenario] packaged-assets-only=1 boot={number}",
            *(f"moddedmc: registered content block {id} (1 states)"
              for id, available in CHECK["controls"](mode)
              if available and id.startswith("quark:")),
            f"12:0{number}:00 INFO Started server; took 2s",
        ]

    def recipes(lead):
        lines = []
        for id, suffix in zip(RECIPES, ("OAK", "LECTERN")):
            lines.extend([
                "Unlocked 1 recipe(s) for tester" if variants else f"Unknown recipe '{id}'",
                marker(lead + "RECIPE_" + suffix),
            ])
        return lines

    def items(cold):
        lines = []
        for id, available in CHECK["controls"](mode):
            if available:
                if not cold:
                    lines.append("Gave 1 [Fictional bookshelf] to tester")
                lines.append("Found 1 matching item(s) on player tester")
            else:
                lines.append(f"Unknown item '{id}'")
        return lines

    return "\n".join([
        *boot(1), marker(mode + "_READY"), *recipes(""), marker("ITEMS_BEGIN"),
        *items(False), marker("ITEMS_END"), "Saved the game", "[scenario] normal-stop exit-code=0",
        *boot(2), marker("COLD_BEGIN"), *recipes("COLD_"), marker("COLD_ITEMS_BEGIN"),
        *items(True), marker("COLD_ITEMS_END"), "[scenario] normal-stop exit-code=0",
    ]) + "\n"


class BookshelfOverlapReceipt(unittest.TestCase):
    def test_four_distinct_cases(self):
        for mode, case in CASES.items():
            with self.subTest(mode=mode):
                expected = {QUARK: "a" * 64}
                if case[2]:
                    expected[SENTINEL] = "b" * 64
                self.assertEqual(verify(synthetic_log(mode), mode), expected)
                for other in CASES.keys() - {mode}:
                    with self.assertRaises(ValueError):
                        verify(synthetic_log(mode), other)

    def test_receipt_rejects_wrong_order_scope_and_admission(self):
        good = synthetic_log("OVERRIDE")
        blocked = synthetic_log("OVERLAP")
        for log, mode in (
            (good.replace("BS_RECIPE_OAK", "BS_RECIPE_LECTERN", 1), "OVERRIDE"),
            (good.replace("Unlocked 1 recipe(s)", "Unlocked 2 recipe(s)", 1), "OVERRIDE"),
            (blocked.replace(f"Unknown recipe '{RECIPES[0]}'", f"Unknown recipe '{RECIPES[1]}'", 1), "OVERLAP"),
            (good.replace(f"registered content block {VARIANTS[0]} (1 states)\n", "", 1), "OVERRIDE"),
            (blocked.replace(f"registered content block {WOODSET} (1 states)\n",
                             f"registered content block {VARIANTS[0]} (1 states)\n"
                             f"registered content block {WOODSET} (1 states)\n", 1), "OVERLAP"),
            (blocked.replace(f"Unknown item '{VARIANTS[0]}'", f"Unknown item '{VARIANTS[0]}_extra'", 1), "OVERLAP"),
            (good.replace("Gave 1 [Fictional bookshelf] to tester", "Gave 1 [Fictional bookshelf] to other", 1), "OVERRIDE"),
            (good.replace("Found 1 matching", "Found 2 matching", 1), "OVERRIDE"),
            (good.replace("[Server] BS_COLD_ITEMS_END",
                          "Gave 1 [Fictional bookshelf] to tester\n[Server] BS_COLD_ITEMS_END", 1), "OVERRIDE"),
            (good.replace("Saved the game\n", "", 1), "OVERRIDE"),
            (good.replace("normal-stop exit-code=0", "normal-stop exit-code=1", 1), "OVERRIDE"),
            (good.replace(f"SHA256 {'b' * 64} {SENTINEL}", f"SHA256 {'c' * 64} {SENTINEL}", 1), "OVERRIDE"),
            (good.replace(f"SHA256 {'b' * 64} {SENTINEL}", f"SHA256 {'b' * 64} other.mmc", 1), "OVERRIDE"),
        ):
            with self.subTest(mode=mode):
                with self.assertRaises(ValueError):
                    verify(log, mode)

    def test_current_native_errors_after_each_stage_are_refused(self):
        good = synthetic_log("OVERRIDE")
        for failure in (
            "Failed to save dimension during shutdown",
            "Failed to save maps during shutdown",
            "Failed to save level.dat",
            "Failed to join map save task:",
            "Failed to join map save task during shutdown",
            "Failed flushing chunk data",
            "Failed flushing entity data",
            "Failed flushing due regions",
            "Failed syncing idle regions",
            "Failed writing Chunk to disk",
            "Failed writing region file",
            "carrier slots exhausted",
            "[bot] error",
        ):
            for stage in ("Saved the game", "[Server] BS_COLD_ITEMS_END"):
                with self.subTest(stage=stage, failure=failure):
                    with self.assertRaisesRegex(ValueError, "failure"):
                        verify(good.replace(stage, stage + "\n[ERROR] " + failure, 1), "OVERRIDE")
        self.assertEqual(verify(good + "Failed to flush socket\n", "OVERRIDE"),
                         {QUARK: "a" * 64, SENTINEL: "b" * 64})

    def test_exact_config_retained_packages_and_only_ordinary_cache(self):
        with tempfile.TemporaryDirectory() as directory:
            quark = b"inert mock Quark package"
            sentinel = b"inert mock presence sentinel"
            qsha = hashlib.sha256(quark).hexdigest()
            ssha = hashlib.sha256(sentinel).hexdigest()
            runs = []
            for mode, (name, _, with_overlap, _, _) in CASES.items():
                run = Path(directory) / mode
                config = run / "config/quark"
                mods = run / "mods"
                config.mkdir(parents=True)
                mods.mkdir()
                (mods / QUARK).write_bytes(quark)
                if with_overlap:
                    (mods / SENTINEL).write_bytes(sentinel)
                (mods / ".cache").mkdir()
                (mods / ".cache/inert").write_bytes(b"opaque test child")
                (config / "variant-bookshelves.json").write_bytes((FIXTURE / name).read_bytes())
                (config / "azalea-wood.json").write_bytes((FIXTURE / "enabled.json").read_bytes())
                (run / "scenario.log").write_text(synthetic_log(mode, qsha, ssha), encoding="utf-8")
                runs.append(run)
            self.assertEqual(verify_all(*runs, ssha), qsha)
            with self.assertRaisesRegex(ValueError, "distinct"):
                verify_all(runs[0], runs[0], runs[2], runs[3], ssha)
            with self.assertRaisesRegex(ValueError, "independent synthetic"):
                verify_all(*runs, "c" * 64)
            config = runs[2] / "config/quark/variant-bookshelves.json"
            config.write_bytes((FIXTURE / "enabled.json").read_bytes())
            with self.assertRaisesRegex(ValueError, "config|bytes"):
                verify_all(*runs, ssha)
            config.write_bytes((FIXTURE / "override.json").read_bytes())
            cache = runs[2] / "mods/.cache"
            (cache / "inert").unlink()
            cache.rmdir()
            self.assertEqual(verify_all(*runs, ssha), qsha)
            cache.write_bytes(b"wrong reserved entry")
            with self.assertRaisesRegex(ValueError, "invalid retained native cache"):
                verify_all(*runs, ssha)
            cache.unlink()
            (runs[2] / "mods" / SENTINEL).write_bytes(b"changed inert sentinel")
            with self.assertRaisesRegex(ValueError, "package bytes"):
                verify_all(*runs, ssha)

    def test_nonreparse_entry_contract_is_checkable_without_following_links(self):
        for ordinary in (CHECK["ordinary_entry"], PACK["ordinary_entry"]):
            self.assertTrue(ordinary(SimpleNamespace(st_mode=stat.S_IFDIR), directory=True))
            self.assertFalse(ordinary(SimpleNamespace(st_mode=stat.S_IFLNK), directory=True))
            self.assertFalse(ordinary(SimpleNamespace(st_mode=stat.S_IFLNK), directory=False))
            self.assertFalse(ordinary(SimpleNamespace(
                st_mode=stat.S_IFDIR, st_file_attributes=stat.FILE_ATTRIBUTE_REPARSE_POINT), directory=True))

    def test_builder_only_packs_exact_inert_bytes_and_never_overwrites(self):
        library_name, member = PACK["native_names"]()
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            library = path / library_name
            library.write_bytes(b"inert test bytes, not a compiled library")
            library_sha = hashlib.sha256(library.read_bytes()).hexdigest()
            package = path / SENTINEL
            with self.assertRaisesRegex(ValueError, "digest"):
                PACK["build"](library, package, "a" * 64, 1)
            self.assertFalse(package.exists())
            with self.assertRaisesRegex(ValueError, "ABI 1"):
                PACK["build"](library, package, library_sha, 2)
            self.assertFalse(package.exists())
            sha = PACK["build"](library, package, library_sha, 1)
            self.assertEqual(sha, hashlib.sha256(package.read_bytes()).hexdigest())
            with zipfile.ZipFile(package) as archive:
                self.assertEqual(archive.namelist(), ["mod.json", member])
                self.assertEqual(json.loads(archive.read("mod.json")), {"id": "woodworks", "version": "0.1.0", "abi": 1})
                self.assertEqual(archive.read(member), library.read_bytes())
            with self.assertRaises(FileExistsError):
                PACK["build"](library, package, library_sha, 1)
            self.assertEqual(sha, hashlib.sha256(package.read_bytes()).hexdigest())

    def test_actual_fixture_scope_and_cold_does_not_regrant_available_items(self):
        for mode, suffix in SUFFIXES.items():
            with self.subTest(mode=mode):
                filename, _, overlap, _, _ = CASES[mode]
                lines = (ROOT / f"tests/scenarios/quark-bookshelf-overlap-{suffix}.txt").read_text().splitlines()
                self.assertIn(f"mods target/mods/quark.mmc{' target/fixtures/' + SENTINEL if overlap else ''}", lines)
                self.assertIn(f"config-file ../fixtures/quark-bookshelf-overlap-gates/{filename} quark/variant-bookshelves.json", lines)
                self.assertIn("config-file ../fixtures/quark-bookshelf-overlap-gates/enabled.json quark/azalea-wood.json", lines)
                self.assertEqual(lines.count("start"), 2)
                self.assertEqual(lines.count("stop"), 2)
                self.assertEqual(lines.count("cmd save-all flush"), 1)
                self.assertEqual([line.removeprefix("cmd recipe give tester ")
                                  for line in lines if line.startswith("cmd recipe give tester ")],
                                 list(RECIPES) * 2)
                cold = lines[lines.index("cmd say BS_COLD_BEGIN"):]
                self.assertNotIn("cmd clear tester", cold)
                for id, available in CHECK["controls"](mode):
                    self.assertEqual(lines.count(f"cmd give tester {id}"), 1 if available else 2)
                    self.assertEqual(cold.count(f"cmd give tester {id}"), 0 if available else 1)
                    self.assertEqual(lines.count(f"cmd clear tester {id} 0"), 2 if available else 0)
                    self.assertTrue(any(
                        (f'if data entity tester Inventory[{{id:"{id}",count:1}}]' if available
                         else f'unless data entity tester Inventory[{{id:"{id}"}}]') in line
                        and line.endswith("run say BS_COLD_ITEMS_END") for line in lines))
                last_stop = max(i for i, line in enumerate(lines) if line == "stop")
                self.assertTrue(all(line.startswith("reject-log ") for line in lines[last_stop + 1:]))
