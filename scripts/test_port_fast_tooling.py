import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import pack_mod
import run_port_tests


class PackModTests(unittest.TestCase):
    def test_pack_crate_no_build_writes_valid_mmc(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "src" / "abi.rs").write_text("pub const ABI_VERSION: u32 = 42;\n", encoding="utf-8")
            (root / "scripts").mkdir(parents=True)
            (root / "scripts" / "mod-dependencies.json").write_text('{"demo": ["curios"]}\n', encoding="utf-8")

            crate_dir = root / "mods" / "demo"
            (crate_dir / "resources" / "data" / "demo").mkdir(parents=True)
            (crate_dir / "resources" / "assets" / "demo").mkdir(parents=True)
            (crate_dir / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "1.2.3"\n', encoding="utf-8")
            (crate_dir / "LICENSE.md").write_text("MIT\n", encoding="utf-8")
            (crate_dir / "resources" / "data" / "demo" / "recipe.json").write_text("{}\n", encoding="utf-8")
            (crate_dir / "resources" / "assets" / "demo" / "lang.json").write_text("{}\n", encoding="utf-8")

            _, entry_lib_name, pattern = pack_mod.host_lib_spec()
            lib_dir = root / "target" / "pack"
            lib_dir.mkdir(parents=True)
            lib_file = lib_dir / pattern.format(stem="demo")
            lib_file.write_bytes(b"ELF-FAKE-BYTES")

            out_dir = root / "out"
            with mock.patch.dict(os.environ, {}, clear=False):
                os.environ.pop("CARGO_TARGET_DIR", None)
                out = pack_mod.pack_crate(
                    crate="demo",
                    root=root,
                    out_dir=out_dir,
                    profile="pack",
                    no_build=True,
                )

            self.assertEqual(out, out_dir / "demo.mmc")
            with zipfile.ZipFile(out, "r") as zf:
                names = set(zf.namelist())
                self.assertEqual(
                    names,
                    {"mod.json", entry_lib_name, "data/demo/recipe.json", "assets/demo/lang.json", "LICENSE.md"},
                )
                meta = json.loads(zf.read("mod.json").decode("utf-8"))
                self.assertEqual(meta, {"id": "demo", "version": "1.2.3", "abi": 42, "dependencies": ["curios"]})
                self.assertEqual(zf.read(entry_lib_name), b"ELF-FAKE-BYTES")
                self.assertEqual(zf.getinfo(entry_lib_name).compress_type, zipfile.ZIP_STORED)

    def test_pack_crate_rejects_self_dependency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaises(ValueError):
                pack_mod.resolve_dependencies("demo", ["demo"], root)


class RunPortTestsTests(unittest.TestCase):
    def test_discover_modules_finds_self(self) -> None:
        modules = run_port_tests.discover_modules()
        self.assertIn("test_port_fast_tooling", modules)


if __name__ == "__main__":
    unittest.main()
