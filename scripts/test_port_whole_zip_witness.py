"""Check the archive-only acceptance fixture builder with bounded synthetic inputs."""

import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

SCRIPT = Path(__file__).resolve().with_name("stage-whole-zip-witness.py")
spec = importlib.util.spec_from_file_location("whole_zip_witness", SCRIPT)
stage_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stage_module)


class WholeZipWitnessTest(unittest.TestCase):
    def test_stage_preserves_english_and_adds_only_exact_synthetic_locale_sizes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source, output = root / "native.mmc", root / "staged.mmc"
            lang = f"{stage_module.LANG}/en_us.json"
            entries = {
                "mod.json": b'{"id":"host-whole-zip-fixture","version":"0.1.0","abi":1}',
                "linux-x86_64.so": b"synthetic opaque bytes",
                lang: b'{"advancements.whole_zip_probe.witness.title":"Whole ZIP OK"}',
            }
            with ZipFile(source, "x") as archive:
                for name, data in entries.items():
                    archive.writestr(name, data)
            before = source.read_bytes()
            with patch.object(stage_module, "LIMIT", 1024), patch.object(stage_module, "LOCALES", 3):
                stage_module.stage(source, output)
                with ZipFile(output) as archive:
                    self.assertEqual(len(archive.namelist()), len(set(archive.namelist())))
                    for name, data in entries.items():
                        self.assertEqual(archive.read(name), data)
                    additions = set(archive.namelist()) - set(entries)
                    self.assertEqual(additions, {f"{stage_module.LANG}/zz_test_{i:02d}.json" for i in range(3)})
                    for name in additions:
                        data = archive.read(name)
                        self.assertEqual(len(data), 1024)
                        self.assertEqual(set(json.loads(data)), {stage_module.TITLE})
                previous = output.read_bytes()
                with self.assertRaises(ValueError):
                    stage_module.stage(output, root / "double.mmc")
                with self.assertRaises(FileExistsError):
                    stage_module.stage(source, output)
                self.assertEqual(output.read_bytes(), previous)
            self.assertEqual(source.read_bytes(), before)

    def test_wrong_package_and_unsafe_paths_never_publish(self):
        for invalid_name, identity in (("../escape", "host-whole-zip-fixture"), ("asset", "wrong")):
            with tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                source, output = root / "native.mmc", root / "staged.mmc"
                with ZipFile(source, "x") as archive:
                    archive.writestr("mod.json", json.dumps({"id": identity}))
                    archive.writestr(f"{stage_module.LANG}/en_us.json", "{}")
                    archive.writestr(invalid_name, b"non-media")
                with self.assertRaises(ValueError):
                    stage_module.stage(source, output)
                self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
