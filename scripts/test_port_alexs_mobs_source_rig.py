"""Source-only rig staging never needs a JAR or unrelated media."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import test_port_alexs_mobs_variant_rigs as fixture_module

stage = fixture_module.stage


class SourceRig(unittest.TestCase):
    def fixture(self, root):
        jar, reviewed = fixture_module.VariantRigs().setup_inputs(root)
        with ZipFile(jar) as src:
            for _, stem, _ in reviewed["textures"]:
                name = stage.PREFIX + f"textures/entity/{stem}.png"
                path = root / "src/main/resources" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(src.read(name))
        jar.unlink()
        # A source-only check should not even try to parse other resource definitions.
        unrelated = root / "src/main/resources" / stage.PREFIX / "sounds.json"
        unrelated.write_text("{ deliberately not JSON")
        return reviewed

    def test_reads_only_eight_inputs(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp) / "source"; out = Path(tmp) / "visuals.zip"
            spec = self.fixture(root)
            with patch.dict(stage.REVIEWED_VARIANT_RIGS["lobster"], spec):
                stage.stage_source_rig(root, out, "lobster")
            paths = {stage.PREFIX + f"textures/entity/{stem}.png" for _, stem, _ in spec["textures"]}
            paths.add(stage.PREFIX + "moddedmc/mob_models/lobster.json")
            with ZipFile(out) as z:
                self.assertEqual(set(z.namelist()), paths)
                self.assertEqual(len(z.namelist()), len(paths))
                for label, stem, _ in spec["textures"]:
                    self.assertEqual(z.read(stage.PREFIX + f"textures/entity/{stem}.png"),
                                     ("synthetic-" + label).encode())

    def test_bad_or_missing_input_never_replaces_pack(self):
        for why in ("changed", "absent", "escape", "big", "source"):
            with self.subTest(why=why), TemporaryDirectory() as tmp:
                parent = Path(tmp); root = parent / "source"
                spec = self.fixture(root); out = parent / "original.zip"; out.write_bytes(b"known-good")
                t = root / "src/main/resources" / stage.PREFIX / "textures/entity/lobster_white.png"
                source = root / stage.SOURCE_MODELS / "ModelLobster.java"
                if why == "changed": t.write_bytes(b"other release")
                if why == "absent": t.unlink()
                if why == "escape":
                    outside = parent / "outside.png"; t.rename(outside)
                    try: t.symlink_to(outside)
                    except OSError: self.skipTest("symlinks unavailable")
                if why == "big":
                    with t.open("wb") as file: file.truncate(stage.MAX_ASSET + 1)
                if why == "source": source.write_bytes(b"other model")
                with patch.dict(stage.REVIEWED_VARIANT_RIGS["lobster"], spec):
                    with self.assertRaises((OSError, ValueError)): stage.stage_source_rig(root, out, "lobster")
                self.assertEqual(out.read_bytes(), b"known-good")
                self.assertEqual(list(parent.glob("original.zip.*")), [])

    def test_input_and_output_must_differ(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp); spec = self.fixture(root)
            texture = root / "src/main/resources" / stage.PREFIX / "textures/entity/lobster_red.png"
            model = root / stage.SOURCE_MODELS / "ModelLobster.java"
            for target in (texture, model):
                before = target.read_bytes()
                with patch.dict(stage.REVIEWED_VARIANT_RIGS["lobster"],spec):
                    with self.assertRaisesRegex(ValueError, "must not replace"):
                        stage.stage_source_rig(root, target, "lobster")
                self.assertEqual(target.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
