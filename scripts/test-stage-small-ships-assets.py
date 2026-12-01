"""Synthetic release fixtures; no original Small Ships assets are needed."""
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from zipfile import ZipFile

spec = importlib.util.spec_from_file_location(
    "stage", Path(__file__).with_name("stage-small-ships-assets.py"))
stage = importlib.util.module_from_spec(spec)
sys.dont_write_bytecode = True
spec.loader.exec_module(stage)


class StageTests(unittest.TestCase):
    def fixture(self, path, *, missing=None, version="2.0.2", wrong_event=False):
        events = {event: {"sounds": [{"name": "smallships:" + name, "stream": True}
                                      for name in names]}
                  for event, names in stage.EVENTS.items()}
        if wrong_event:
            events["sail_move"]["sounds"][0]["name"] = "smallships:../bad"
        with ZipFile(path, "w") as jar:
            jar.writestr("fabric.mod.json", json.dumps({"id": "smallships", "version": version}))
            jar.writestr(stage.PREFIX + "sounds.json", json.dumps(events))
            for names in stage.EVENTS.values():
                for name in names:
                    if name != missing:
                        jar.writestr(stage.PREFIX + f"sounds/{name}.ogg", b"OggSsynthetic")
            jar.writestr(stage.PREFIX + "lang/en_us.json", json.dumps({
                "subtitles.smallships.sail_move": "Sail moves", "unrelated": "omit"}))
            jar.writestr("unrelated.class", b"omit")

    def test_only_release_audio_and_subtitles(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source, output = root / "source.jar", root / "pack.zip"
            self.fixture(source)
            stage.stage(source, output)
            with ZipFile(output) as pack:
                self.assertEqual(len(pack.namelist()), 24)
                self.assertEqual(json.loads(pack.read(stage.PREFIX + "lang/en_us.json")),
                                 {"subtitles.smallships.sail_move": "Sail moves"})
                self.assertNotIn("unrelated.class", pack.namelist())

    def test_incomplete_wrong_version_or_invalid_reference_preserves_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source, output = root / "source.jar", root / "pack.zip"
            output.write_bytes(b"previous")
            for options in ({"missing": "entity/ship/cannon_shot_5"},
                            {"version": "2.0.1"}, {"wrong_event": True}):
                self.fixture(source, **options)
                with self.assertRaises(ValueError):
                    stage.stage(source, output)
                self.assertEqual(output.read_bytes(), b"previous")


if __name__ == "__main__":
    unittest.main()
