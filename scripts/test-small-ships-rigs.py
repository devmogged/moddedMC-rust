"""Synthetic model builder fixtures for the local Small Ships rig converter."""
import importlib.util
from pathlib import Path
import sys
import unittest

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("rigs", Path(__file__).with_name("small-ships-rigs.py"))
rigs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rigs)


MODEL = """
public static LayerDefinition createBodyLayer() {
    MeshDefinition mesh = new MeshDefinition();
    PartDefinition root = mesh.getRoot();
    PartDefinition body = root.addOrReplaceChild("body", CubeListBuilder.create(),
        PartPose.offset(2, 4, 6));
    PartDefinition cargo = body.addOrReplaceChild("box", CubeListBuilder.create()
        .texOffs(8, 3).mirror().addBox(1F, -2F, 3F, 4F, 5F, 6F, new CubeDeformation(0F))
        .mirror(false).addBox(-1F, 1F, 0F, 2F, 3F, 4F, new CubeDeformation(0.2F)),
        PartPose.offsetAndRotation(1, 2, 3, 0F, 0F, 1.57079632679F));
    return LayerDefinition.create(mesh, 128, 64);
}
public Model(ModelPart part) { this.crate = part.getChild("box"); }
void setup() { this.crate.visible = ship.getInvFillState() >= 30; }
"""


class RigTests(unittest.TestCase):
    def test_nested_absolute_pivots_mirror_inflate_and_radians(self):
        geometry = rigs.parse_model(MODEL, "fixture")
        model = geometry["minecraft:geometry"][0]
        self.assertEqual(model["description"]["texture_width"], 128)
        body, cargo = model["bones"]
        self.assertEqual(body["pivot"], [2, -4, 6])
        self.assertEqual(cargo["parent"], "body")
        self.assertEqual(cargo["pivot"], [3, -6, 9])
        self.assertAlmostEqual(cargo["rotation"][2], 90)
        first, second = cargo["cubes"]
        self.assertEqual(first["origin"], [4, -9, 12])
        self.assertEqual(first["size"], [4, 5, 6])
        self.assertEqual(first["uv"], [8, 3])
        self.assertTrue(first["mirror"])
        self.assertFalse(second["mirror"])
        self.assertEqual(second["inflate"], 0.2)

    def test_cargo_clips_match_source_threshold(self):
        geometry = rigs.parse_model(MODEL, "fixture")
        animations = rigs.clips(MODEL, geometry, False)["animations"]
        for stage in range(5):
            scale = animations[f"animation.smallships.stage_{stage}"]["bones"]["cargo"]["scale"]
            self.assertEqual(scale, [1, 1, 1] if stage >= 2 else [0, 0, 0])

    def test_unknown_builder_is_not_silently_dropped(self):
        with self.assertRaises(ValueError):
            rigs.parse_model(MODEL.replace(".mirror(false)", ".unsupported()"), "fixture")


if __name__ == "__main__":
    unittest.main()
