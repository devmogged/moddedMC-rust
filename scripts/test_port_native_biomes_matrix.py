"""Synthetic receipt/packaging controls; the actual matrix runs against pack-dev."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import qualify_native_biomes as matrix


class NativeBiomeMatrixTests(unittest.TestCase):
    def test_real_seed_and_overlap_are_both_required(self):
        stock = "Seed: [12345]\n"
        receipt = stock + "native biome fixture: observed seed=12345\n"
        overlap = matrix.OVERLAP_LINE + "\n"
        matrix.validate_receipt(receipt + overlap, 12345, True, True)
        matrix.validate_receipt(receipt, 12345, True, False)
        matrix.validate_receipt(stock, 12345, False, False)
        for log, seed, with_mod, require in (
            (receipt, 12345, True, True),
            (stock + overlap, 12345, True, True),
            ("Seed: [12346]\n" + receipt, 12345, True, False),
            ("native biome fixture: observed seed=12345\n", 12345, True, False),
            ("", 12345, False, False),
            (receipt + overlap, 12346, True, True),
            (receipt + "native biome fixture: observed seed=12346\n", 12345, True, False),
            (receipt + "native biome fixture: observed seed=12345broken\n", 12345, True, False),
            (receipt, 12345, False, False),
            (stock + overlap, 12345, False, False),
            (stock + "native biome fixture: observed seed=x\n", 12345, False, False),
        ):
            with self.subTest(log=log, seed=seed, with_mod=with_mod, require=require):
                with self.assertRaises(ValueError):
                    matrix.validate_receipt(log, seed, with_mod, require)

    def test_selected_archive_and_actual_run_receipt(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            library = root / "fixture.so"
            library.write_bytes(b"synthetic, never executed")
            package = root / "abi_biomes.mmc"
            package_sha = matrix.create_package(library, package, "linux-x86_64.so", 1)
            with zipfile.ZipFile(package) as archive:
                self.assertEqual(archive.namelist(), ["mod.json", "linux-x86_64.so"])
                self.assertEqual(json.loads(archive.read("mod.json")), {
                    "id": "abi_biomes", "version": "0.1.0", "abi": 1,
                })
                self.assertEqual(archive.read("linux-x86_64.so"), library.read_bytes())
            with self.assertRaises(FileExistsError):
                matrix.create_package(library, package, "linux-x86_64.so", 1)
            server = root / "pack-dev"
            server.write_bytes(b"synthetic, never executed")
            server_sha = matrix.digest(server)
            run = root / "world"
            mods = run / "mods"
            mods.mkdir(parents=True)
            log = run / "scenario.log"
            staged = mods / package.name
            staged.write_bytes(package.read_bytes())
            log.write_text("Seed: [12345]\nnative biome fixture: observed seed=12345\n" + matrix.OVERLAP_LINE + "\n",
                           encoding="utf-8")
            self.assertEqual(matrix.verify_case(
                run, server, server_sha, package, package_sha, 12345, True, True
            ), matrix.digest(log))
            staged.write_bytes(b"different archive")
            with self.assertRaises(ValueError):
                matrix.verify_case(run, server, server_sha, package, package_sha, 12345, True, True)
            staged.unlink()
            log.write_text("Seed: [12345]\n", encoding="utf-8")
            matrix.verify_case(run, server, server_sha, package, package_sha, 12345, False, False)
            staged.write_bytes(package.read_bytes())
            with self.assertRaises(ValueError):
                matrix.verify_case(run, server, server_sha, package, package_sha, 12345, False, False)


if __name__ == "__main__":
    unittest.main()
