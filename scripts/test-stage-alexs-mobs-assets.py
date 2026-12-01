import importlib.util
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from zipfile import ZipFile


spec = importlib.util.spec_from_file_location(
    "stage_assets", Path(__file__).with_name("stage-alexs-mobs-assets.py")
)
assets = importlib.util.module_from_spec(spec)
spec.loader.exec_module(assets)


class StageAssetsTest(unittest.TestCase):
    def fixture(self, directory, *, missing=False, malicious=False):
        jar = directory / assets.RELEASE
        prefix = assets.PREFIX
        events = {
            name: {"sounds": [{"name": "alexsmobs:shared"}], "subtitle": name}
            for name in assets.DESERT_EVENTS
        }
        events["unrelated"] = {"sounds": ["alexsmobs:unrelated"]}
        if malicious:
            events[assets.DESERT_EVENTS[0]]["sounds"] = ["alexsmobs:../escape"]
        with ZipFile(jar, "w") as source:
            source.writestr(prefix + "sounds.json", json.dumps(events))
            if not missing:
                source.writestr(prefix + "sounds/shared.ogg", b"local fixture")
            source.writestr(prefix + "sounds/unrelated.ogg", b"unrelated")
            source.writestr(prefix + "lang/en_us.json", json.dumps({
                assets.DESERT_EVENTS[0]: "subtitle",
                "unrelated": "do not copy",
            }))
        return jar

    def test_only_selected_events_and_dependencies(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            jar = self.fixture(directory)
            out = directory / "stage.zip"
            assets.stage(jar, out)
            with ZipFile(out) as staged:
                prefix = assets.PREFIX
                self.assertEqual(set(staged.namelist()), {
                    prefix + "sounds.json", prefix + "sounds/shared.ogg",
                    prefix + "lang/en_us.json",
                })
                self.assertEqual(set(json.loads(staged.read(prefix + "sounds.json"))),
                                 set(assets.DESERT_EVENTS))
                self.assertEqual(json.loads(staged.read(prefix + "lang/en_us.json")),
                                 {assets.DESERT_EVENTS[0]: "subtitle"})
                self.assertEqual(staged.read(prefix + "sounds/shared.ogg"), b"local fixture")

    def test_failed_stage_preserves_existing_output(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            out = directory / "stage.zip"
            out.write_bytes(b"previous")
            with self.assertRaises(KeyError):
                assets.stage(self.fixture(directory, missing=True), out)
            self.assertEqual(out.read_bytes(), b"previous")
            self.assertEqual(list(directory.glob("stage.zip.*")), [])

    def test_reject_traversal_and_wrong_release_name(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            out = directory / "stage.zip"
            with self.assertRaises(ValueError):
                assets.stage(self.fixture(directory, malicious=True), out)
            with self.assertRaises(ValueError):
                assets.stage(directory / "alexsmobs-1.22.6.jar", out)
            self.assertFalse(out.exists())

    def test_malformed_optional_translation_does_not_discard_audio(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            jar = self.fixture(directory)
            with ZipFile(jar, "a") as source:
                source.writestr(assets.PREFIX + "lang/broken.json", "{")
            out = directory / "stage.zip"
            with contextlib.redirect_stderr(io.StringIO()) as warnings:
                assets.stage(jar, out)
            self.assertIn("lang/broken.json", warnings.getvalue())
            with ZipFile(out) as staged:
                self.assertNotIn(assets.PREFIX + "lang/broken.json", staged.namelist())
                self.assertIn(assets.PREFIX + "sounds/shared.ogg", staged.namelist())


if __name__ == "__main__":
    unittest.main()
