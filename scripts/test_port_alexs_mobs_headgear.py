import io
import struct
import unittest
from zipfile import ZipFile

import alexs_mobs_headgear as gear


def synthetic(first, second):
    return """
    public static LayerDefinition createArmorLayer(CubeDeformation deformation) {
        MeshDefinition meshdefinition = HumanoidModel.createMesh(deformation, 0.0F);
        PartDefinition partdefinition = meshdefinition.getRoot();
        PartDefinition head = partdefinition.getChild("head");
    """ + first + second + """
        return LayerDefinition.create(meshdefinition, 64, 32);
    }
    """


A = """
head.addOrReplaceChild("left", CubeListBuilder.create().texOffs(3, 17)
    .addBox(0F, -5.5F, -4F, 10F, 6F, 8F, deformation),
    PartPose.offset(5F, -8F, 1F));
"""
B = """
head.addOrReplaceChild("right", CubeListBuilder.create().texOffs(4, 18)
    .mirror().addBox(-10F, -5.5F, -4F, 10F, 6F, 8F,
    new CubeDeformation(0.2F)),
    PartPose.offsetAndRotation(-5F, -8F, 1F, 1.0472F, 0F, 0F));
"""


class WornEquipment(unittest.TestCase):
    def test_boot_feathers_bind_to_separate_legs(self):
        right = A.replace("head.", "rightleg.").replace('"left"', '"featherr"')
        left = B.replace("head.", "leftleg.").replace('"right"', '"featherl"')
        source = synthetic(right, left).replace(
            "createMesh(deformation, 0.0F)", "createMesh(deformation, 1.0F)"
        ).replace(
            'PartDefinition head = partdefinition.getChild("head");',
            'PartDefinition leftleg = partdefinition.getChild("left_leg");'
            'PartDefinition rightleg = partdefinition.getChild("right_leg");'
        ).replace("8F, deformation)", "0F, new CubeDeformation(0))").replace(
            "8F,\n    new CubeDeformation(0.2F)", "0F, new CubeDeformation(0)"
        )
        parts = gear.mesh(source, 0.5, boots=True)["root"]["children"]
        for side in ("left", "right"):
            leg = parts[side + "_leg"]
            self.assertEqual(leg["cubes"][0]["grow"], [0.5] * 3)
            part = leg["children"]["feather" + side[0]]
            cube = part["cubes"][0]
            self.assertEqual(cube["size"], [10, 6, 0])
            self.assertEqual(cube["grow"], [0] * 3)
            self.assertEqual(cube.get("mirror", False), side == "left")
        for invalid in (
            source.replace("leftleg.add", "rightleg.add"),
            source.replace("0F, new Cube", "-1F, new Cube"),
            source.replace("CubeDeformation(0)", "CubeDeformation(1)"),
        ):
            with self.assertRaises(ValueError):
                gear.mesh(invalid, 0.5, boots=True)
        with self.assertRaises(ValueError):
            gear.mesh(source, 0.5)

    def test_pose_uv_mirror_and_inherited_parts(self):
        result = gear.mesh(synthetic(A, B), 0.5)
        self.assertEqual(result["size"], [64, 32])
        parts = result["root"]["children"]
        self.assertEqual(set(parts), {
            "head", "body", "left_arm", "right_arm", "left_leg", "right_leg",
        })
        head = parts["head"]
        self.assertEqual(head["cubes"][0]["grow"], [0.5] * 3)
        children = head["children"]
        self.assertEqual(children["hat"]["cubes"][0]["uv"], [32, 0])
        self.assertEqual(children["hat"]["cubes"][0]["grow"], [1] * 3)
        self.assertEqual(children["left"]["pose"], [5, -8, 1, 0, 0, 0, 1, 1, 1])
        right = children["right"]
        self.assertEqual(right["pose"], [-5, -8, 1, 1.0472, 0, 0, 1, 1, 1])
        cube = right["cubes"][0]
        self.assertTrue(cube["mirror"])
        self.assertEqual(cube["uv"], [4, 18])
        self.assertEqual(cube["grow"], [0.2] * 3)
        self.assertEqual(cube["origin"], [-10, -5.5, -4])

    def test_normal_method_only(self):
        normal = synthetic(A, B)
        seasonal = normal.replace("createArmorLayer(", "createArmorLayerAprilFools(")
        self.assertEqual(
            gear.mesh(normal + seasonal + "/* " + A + " */", 0.5),
            gear.mesh(normal, 0.5),
        )

    def test_registration_deformation(self):
        java = ("event.registerLayerDefinition(FEDORA, () -> "
                "ModelFedora.createArmorLayer(new CubeDeformation(0.5F)));")
        self.assertEqual(gear.deformation(java, "fedora", "Fedora"), 0.5)
        with self.assertRaises(ValueError):
            gear.deformation(java + java, "fedora", "Fedora")

    def test_rejects_partial_or_unknown_builder(self):
        for body in (
            synthetic(A, ""),
            synthetic(A, A),
            synthetic(A, B.replace(".mirror()", ".unsupported()")),
            synthetic(A, B.replace("1.0472F", "Float.NaN")),
        ):
            with self.subTest(body=body), self.assertRaises(ValueError):
                gear.mesh(body, 0.5)

    def test_wrong_archive_writes_nothing(self):
        original = io.BytesIO()
        with ZipFile(original, "w") as archive:
            archive.writestr("synthetic", b"fixture")
        with ZipFile(original) as source, ZipFile(io.BytesIO(), "w") as output:
            with self.assertRaisesRegex(ValueError, "release archive"):
                gear.stage_worn_meshes(source, output, ".")
            self.assertEqual(output.namelist(), [])

    def test_texture_identity_and_dimensions(self):
        image = (b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
                 + struct.pack(">II", 64, 32))
        original = io.BytesIO()
        with ZipFile(original, "w") as archive:
            archive.writestr(gear.PREFIX + "textures/armor/fixture.png", image)
        with ZipFile(original) as source:
            self.assertEqual(
                gear.texture(source, "fixture", gear.blob(image), [64, 32]),
                image,
            )
            with self.assertRaisesRegex(ValueError, "dimensions"):
                gear.texture(source, "fixture", gear.blob(image), [64, 64])
            with self.assertRaisesRegex(ValueError, "wrong release"):
                gear.texture(source, "fixture", "0" * 40, [64, 32])
