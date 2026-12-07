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

    def test_banners_preserve_nested_poses_uvs_and_reefing(self):
        source = """
public static LayerDefinition createBodyLayer() {
    MeshDefinition mesh = new MeshDefinition();
    PartDefinition root = mesh.getRoot();
    PartDefinition luff = root.addOrReplaceChild("luff", CubeListBuilder.create(),
        PartPose.offset(0, -12, 0));
    PartDefinition upper = luff.addOrReplaceChild("segment_0", CubeListBuilder.create()
        .texOffs(0, 0).addBox(0, 0, -10, 0, 20, 20, new CubeDeformation(0)),
        PartPose.offset(0, 0, 0));
    PartDefinition lower = upper.addOrReplaceChild("segment_1", CubeListBuilder.create()
        .texOffs(0, 0).addBox(0, 0, -10, 0, 20, 20, new CubeDeformation(0)),
        PartPose.offsetAndRotation(0, 20, 0, 0, 0, 0.25F));
    return LayerDefinition.create(mesh, 64, 64);
}
boolean visible(int stage, int segment) {
    switch (stage) {
        case 0, 1 -> { return false; }
        case 2 -> { return segment == 0; }
        case 3 -> { return segment == 0 || segment == 1; }
    }
    return true;
}
"""
        sail = rigs.cloth_model(source, "fixture", 3.1, True)
        self.assertEqual(sail["y_offset"], 3.1)
        root, upper, lower = sail["parts"]
        self.assertEqual(root["offset"], [0, -12, 0])
        self.assertEqual(lower["parent"], 1)
        self.assertEqual(lower["offset"], [0, 20, 0])
        self.assertAlmostEqual(lower["rotation"][2], 0.25)
        self.assertEqual(upper["strip"]["first_stage"], 2)
        self.assertEqual(lower["strip"]["first_stage"], 3)
        self.assertEqual(lower["strip"]["v"], 0.5)
        self.assertTrue(lower["strip"]["x_plane"])

        staff = rigs.cloth_model(source, "fixture", 3.1, False)["parts"]
        self.assertTrue(staff[0]["wind_pivot"])
        self.assertEqual(staff[1]["bend_weight"], 0.5)
        self.assertEqual(staff[2]["strip"]["first_stage"], 0)

    def test_unknown_builder_is_not_silently_dropped(self):
        with self.assertRaises(ValueError):
            rigs.parse_model(MODEL.replace(".mirror(false)", ".unsupported()"), "fixture")


if __name__ == "__main__":
    unittest.main()
