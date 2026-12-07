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
    def test_model_extraction_preserves_hierarchy_planes_mirror_and_keyframes(self):
        source = """
        public ModelExample() {
            texWidth = 64;
            texHeight = 32;
            root = new AdvancedModelBox(this, "root");
            root.setPos(0.0F, 24.0F, 0.0F);
            child = new AdvancedModelBox(this, "child");
            root.addChild(child);
            child.setRotationPoint(1F, -2F, 3F);
            setRotationAngle(child, 0.25F, 0F, -0.5F);
            child.setTextureOffset(3, 4).addBox(-1F, -2F, 0F, 2F, 4F, 0F, 0F, true);
            this.updateDefaultPose();
        }
        public void animate(IAnimatedEntity entity) {
            animator.update(entity);
            animator.setAnimation(EntityExample.ANIMATION_BITE);
            animator.startKeyframe(5);
            animator.rotate(child, Maths.rad(90), 0, 0);
            animator.endKeyframe();
            animator.resetKeyframe(3);
        }
        """
        model = assets.model_data(source, "Example", ("example",))
        self.assertEqual(model["texture_size"], [64, 32])
        child = model["parts"][1]
        self.assertEqual(child["parent"], "root")
        self.assertEqual(child["pivot"], [1, -2, 3])
        self.assertEqual(child["rotation"], [0.25, 0, -0.5])
        self.assertEqual(child["cubes"][0]["size"], [2, 4, 0])
        self.assertTrue(child["cubes"][0]["mirror"])
        frames = model["keyframes"]["bite"]
        self.assertEqual([frame["ticks"] for frame in frames], [5, 3])
        self.assertAlmostEqual(frames[0]["transforms"][0]["value"][0], 1.57079632679)
        self.assertEqual(frames[1]["transforms"], [])
        with self.assertRaises(ValueError):
            assets.model_data(source.replace("this.updateDefaultPose();", "unsupported();"),
                              "Example", ("example",))

    def fixture(self, directory, *, missing=False, malicious=False):
        jar = directory / assets.RELEASE
        prefix = assets.PREFIX
        events = {
            name: {"sounds": [{"name": "alexsmobs:shared"}], "subtitle": name}
            for name in assets.SOUND_EVENTS
        }
        events["unrelated"] = {"sounds": ["alexsmobs:unrelated"]}
        if malicious:
            events[assets.SOUND_EVENTS[0]]["sounds"] = ["alexsmobs:../escape"]
        with ZipFile(jar, "w") as source:
            source.writestr(prefix + "sounds.json", json.dumps(events))
            if not missing:
                source.writestr(prefix + "sounds/shared.ogg", b"local fixture")
            source.writestr(prefix + "sounds/unrelated.ogg", b"unrelated")
            for path in assets.PORTAL_PARTICLE:
                source.writestr(prefix + path, b"particle fixture")
            for path in assets.BANNER_TEXTURES:
                source.writestr(prefix + path, b"banner texture fixture")
            source.writestr(prefix + "lang/en_us.json", json.dumps({
                assets.SOUND_EVENTS[0]: "subtitle",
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
                    *(prefix + path for path in assets.PORTAL_PARTICLE),
                    *(prefix + path for path in assets.BANNER_TEXTURES),
                })
                self.assertEqual(set(json.loads(staged.read(prefix + "sounds.json"))),
                                 set(assets.SOUND_EVENTS))
                self.assertEqual(json.loads(staged.read(prefix + "lang/en_us.json")),
                                 {assets.SOUND_EVENTS[0]: "subtitle"})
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

    def test_full_release_preserves_assets_and_bridges_static_item_models(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            jar = self.fixture(directory)
            prefix = assets.PREFIX
            static = b'{"parent":"minecraft:item/generated","textures":{"layer0":"alexsmobs:item/gazelle_horn"}}'
            dynamic = b'{"parent":"minecraft:item/generated","overrides":[]}'
            with ZipFile(jar, "a") as source:
                source.writestr(prefix + "models/item/gazelle_horn.json", static)
                source.writestr(prefix + "models/item/dynamic.json", dynamic)
                source.writestr(prefix + "textures/item/gazelle_horn.png", b"texture")
                source.writestr(prefix + "book/animal_dictionary/pl_pl/devil's_hole_pupfish.txt", b"entry")
                source.writestr("assets/other/private.png", b"unrelated namespace")
            out = directory / "stage.zip"
            assets.stage(jar, out, all_assets=True)
            with ZipFile(out) as staged, ZipFile(jar) as source:
                self.assertEqual(staged.read(prefix + "sounds.json"), source.read(prefix + "sounds.json"))
                self.assertEqual(staged.read(prefix + "lang/en_us.json"), source.read(prefix + "lang/en_us.json"))
                self.assertEqual(staged.read(prefix + "models/item/gazelle_horn.json"), static)
                self.assertEqual(staged.read(prefix + "textures/item/gazelle_horn.png"), b"texture")
                self.assertEqual(staged.read(prefix + "book/animal_dictionary/pl_pl/devils_hole_pupfish.txt"), b"entry")
                self.assertEqual(json.loads(staged.read(prefix + "moddedmc/item_definitions/gazelle_horn.json")),
                                 {"model": {"type": "minecraft:model", "model": "alexsmobs:item/gazelle_horn"}})
                self.assertNotIn(prefix + "moddedmc/item_definitions/dynamic.json", staged.namelist())
                self.assertNotIn("assets/other/private.png", staged.namelist())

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
