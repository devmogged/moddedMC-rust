"""Exercise the one-port fixture builder using only synthetic package bytes."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile


SCRIPT = Path(__file__).resolve().with_name("stage-game-pack-witness.py")
FIXTURE = SCRIPT.parents[1] / "tests/fixtures/game-pack-one-port"
LANG = "assets/demo/lang/en_us.json"
SONG = "data/demo/jukebox_song/one_port_witness.json"
TRANSLATION = "jukebox_song.demo.one_port_witness"


class GamePackWitnessTest(unittest.TestCase):
    def contents(self, path: Path) -> dict[str, bytes]:
        with ZipFile(path) as archive:
            names = archive.namelist()
            self.assertEqual(len(names), len(set(names)), "duplicate output entries")
            return {name: archive.read(name) for name in names}

    def test_variants_only_change_one_translation(self):
        source_entries = {
            "mod.json": b'{"id":"counter","version":"0.0.1","abi":1}',
            "linux-x86_64.so": b"synthetic opaque counter payload",
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "counter.mmc"
            with ZipFile(source, "x") as archive:
                for name, data in source_entries.items():
                    archive.writestr(name, data)
            source_bytes = source.read_bytes()

            packages = {}
            for variant in ("A", "B"):
                staged = root / variant / "counter.mmc"
                staged.parent.mkdir()
                subprocess.run(
                    [sys.executable, str(SCRIPT), str(source), str(staged), "--variant", variant],
                    cwd=root,
                    check=True,
                    timeout=20,
                )
                packages[variant] = self.contents(staged)
            self.assertEqual(source.read_bytes(), source_bytes)

        a, b = packages["A"], packages["B"]
        self.assertEqual(set(a), set(source_entries) | {LANG, SONG})
        self.assertEqual(set(b), set(a))
        self.assertEqual([name for name in a if a[name] != b[name]], [LANG])
        for name, data in source_entries.items():
            self.assertEqual(a[name], data)
            self.assertEqual(b[name], data)
        self.assertEqual(a[SONG], (FIXTURE / SONG).read_bytes())
        lang_fixture = json.loads((FIXTURE / LANG).read_bytes())
        self.assertEqual(lang_fixture, {TRANSLATION: "One Port A"})
        self.assertEqual(json.loads(a[LANG]), lang_fixture)
        self.assertEqual(json.loads(b[LANG]), {TRANSLATION: "One Port B"})
