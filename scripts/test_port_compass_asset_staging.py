"""Exercise Compass staging without acquiring or using original release assets."""

import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from zipfile import ZipFile


SCRIPT = Path(__file__).with_name("stage-compasses-assets.py")
SPEC = importlib.util.spec_from_file_location("stage_compasses_assets", SCRIPT)
STAGER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(STAGER)


def fixture(path, namespace, omit=None):
    prefix = f"assets/{namespace}/"
    entries = [
        {"threshold": 0 if step == 0 else step - 0.5,
         "model": {"type": "minecraft:model",
                   "model": f"{namespace}:item/{namespace}_{(step + 16) % 32:02}"}}
        for step in range(33)
    ]
    members = {
        f"{prefix}items/{namespace}.json": json.dumps({
            "model": {"property": f"{namespace}:angle", "scale": 32, "entries": entries},
        }).encode(),
        f"{prefix}lang/en_us.json": json.dumps({f"item.{namespace}": namespace}).encode(),
    }
    # Staging copies opaque frame bytes; no graphics client is involved.
    for frame in range(32):
        members[f"{prefix}models/item/{namespace}_{frame:02}.json"] = b"{}"
        members[f"{prefix}textures/item/{namespace}_{frame:02}.png"] = bytes([frame])
    if omit:
        del members[omit]
    with ZipFile(path, "w") as archive:
        for name, content in members.items():
            archive.writestr(name, content)
    return entries, members


class CompassAssetStagingTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.nature = self.root / "nature.jar"
        self.explorer = self.root / "explorer.jar"
        self.output = self.root / "compasses-release-assets.zip"
        self.first = fixture(self.nature, "naturescompass")

    def test_late_missing_frame_preserves_existing_archive(self):
        with ZipFile(self.output, "w") as old:
            old.writestr("previous-complete-pack", b"keep")
        prior = self.output.read_bytes()
        last_frame = "assets/explorerscompass/textures/item/explorerscompass_31.png"
        fixture(self.explorer, "explorerscompass", omit=last_frame)
        with self.assertRaisesRegex(KeyError, "explorerscompass_31"):
            STAGER.stage(self.nature, self.explorer, self.output)
        self.assertEqual(self.output.read_bytes(), prior)
        self.assertEqual(set(self.root.iterdir()), {self.nature, self.explorer, self.output})

    def test_missing_second_input_does_not_leave_partial_output(self):
        with self.assertRaises(FileNotFoundError):
            STAGER.stage(self.nature, self.explorer, self.output)
        self.assertEqual(set(self.root.iterdir()), {self.nature})

    def test_input_cannot_also_be_the_output(self):
        for target in [self.nature, self.explorer]:
            with self.subTest(target=target.name):
                fixture(self.nature, "naturescompass")
                fixture(self.explorer, "explorerscompass")
                before = [path.read_bytes() for path in (self.nature, self.explorer)]
                with self.assertRaisesRegex(ValueError, "Output must differ"):
                    STAGER.stage(self.nature, self.explorer, target)
                self.assertEqual([path.read_bytes() for path in (self.nature, self.explorer)], before)

    def test_success_replaces_previous_output_with_both_compasses(self):
        self.output.write_bytes(b"old staged output")
        second = fixture(self.explorer, "explorerscompass")
        STAGER.stage(self.nature, self.explorer, self.output)
        with ZipFile(self.output) as archive:
            self.assertEqual(len(archive.namelist()), 132)
            for namespace, (entries, members) in zip(
                ["naturescompass", "explorerscompass"], [self.first, second], strict=True,
            ):
                prefix = f"assets/{namespace}/"
                for path, content in members.items():
                    if not path.startswith(prefix + "items/"):
                        self.assertEqual(archive.read(path), content)
                name = f"{prefix}moddedmc/item_definitions/{namespace}.json"
                model = json.loads(archive.read(name))["model"]
                self.assertEqual(model["component"], "minecraft:lodestone_tracker")
                for branch, target in [("on_true", "lodestone"), ("on_false", "spawn")]:
                    self.assertEqual(model[branch]["target"], target)
                    self.assertEqual(model[branch]["entries"], entries)
        self.assertEqual(set(self.root.iterdir()), {self.nature, self.explorer, self.output})
