package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.world.entity.Pose;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class RigLookTransformsTest {
    private static final String LOOK = """
            {"part":"body","yaw_gain":-1.5,"pitch_gain":0.5,
             "yaw_limit_degrees":45,"pitch_limit_degrees":15}
            """;
    private static final String MODEL = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/panel.png"],
             "parts":[
                {"name":"body","pivot":[0,0,0],"rotation":[0.2,0.3,0],"cubes":[]},
                {"name":"hand","parent":"body","pivot":[16,0,0],"rotation":[0,0,0],"cubes":[
                   {"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]}],
             "keyframes":{"still":[{"ticks":4,"transforms":[
                 {"operation":"rotate","part":"body","value":[0.1,0.15,0]},
                 {"operation":"scale","part":"body","value":[1,1.2,1]}]}]},
             "hold_final_poses":["still"],
             "materials":{"second":{"texture":"example:textures/entity/panel.png","mode":"cutout",
                                    "parts":["hand"]}},
             "cycles":[{"part":"body","axis":"yaw","clock":"entity","frequency":1,
                        "amplitude":0.25,"phase":0,"bias":0,"inverted":false}],
             "baby_bone_scales":{"body":[1,1.5,1]},
             "equipment_anchors":[{"slot":"mainhand","bone":"hand","translation":[0,0,0],"rotation":[0,0,0]}]}
            """;

    private static JsonObject model() {
        return JsonParser.parseString(MODEL).getAsJsonObject();
    }

    private static float radians(double degrees) {
        return (float) Math.toRadians(degrees);
    }

    private static Map<String, MobPresentation.PartTransform> network() {
        return Map.of("body", new MobPresentation.PartTransform(new MobPresentation.Vector(0, 3, 0),
                new MobPresentation.Vector(.05f, .2f, 0), new MobPresentation.Vector(1, .5f, 1), true));
    }

    private static MobModels.Frame frame(MobModels.Definition d, boolean admitted, float yaw, float pitch) {
        return new MobModels.Frame(d, d.texture(), null, "still", 4, 0, 0, yaw, pitch, true,
                null, "", network(), "", null, 0, null, List.of(), 0, Float.NaN, admitted);
    }

    private static void assertBone(MobModels.Frame frame, float pitch, float yaw) {
        var model = frame.definition().model();
        model.setupAnim(frame);
        var body = model.root().getChild("body");
        assertEquals(pitch, body.xRot, .0001f);
        assertEquals(yaw, body.yRot, .0003f);
        assertEquals(.9f, body.yScale, .0001f);
        assertEquals(3f, body.y, .0001f);
    }

    @Test void actualLivingPoseGainsClampAndResetAcrossMaterials() {
        var json = model();
        var legacy = MobModels.parse(json);
        assertBone(frame(legacy, true, 90, 40), .35f, .90f);

        json.add("look_transforms", JsonParser.parseString("[" + LOOK + "]"));
        var d = MobModels.parse(json);
        var look = frame(d, true, 90, 40);
        var material = look.forMaterial("second");
        assertTrue(material.livingLook());
        assertEquals(90f, material.headYaw());
        assertEquals(40f, material.headPitch());
        assertSame(look, material.baseFrame());
        for (var pass : List.of(look, material, look))
            assertBone(pass, .35f + radians(15), .90f + radians(-45));
        // Interior, opposite signs and extreme finite samples use the same bounded rule.
        assertBone(frame(d, true, -20, -20), .35f + radians(-10), .90f + radians(30));
        assertBone(frame(d, true, Float.MAX_VALUE, -Float.MAX_VALUE), .35f + radians(-15), .90f + radians(-45));

        for (var bypass : List.of(frame(d, false, 90, 40), frame(d, true, 0, 0),
                frame(d, true, Float.NaN, 40), frame(d, true, 90, Float.POSITIVE_INFINITY))) {
            assertBone(bypass, .35f, .90f);
            assertBone(bypass.forMaterial("second"), .35f, .90f);
        }
        // The previous full Frame constructor preserves its sampled fields but never opts in.
        var old = new MobModels.Frame(d, d.texture(), null, "still", 4, 0, 0, 90, 40, true,
                null, "", network(), "", null, 0, null, List.of(), 0, Float.NaN);
        assertFalse(old.livingLook());
        assertEquals(90f, old.headYaw());
        assertBone(old, .35f, .90f);
        assertBone(look, .35f + radians(15), .90f + radians(-45));
    }

    @Test void livingAdmissionIsExplicitAndOrdinaryStandingOnly() {
        var state = new LivingEntityRenderState();
        state.pose = Pose.STANDING;
        state.yRot = 55;
        state.xRot = -20;
        assertTrue(MobModels.admitLivingLook(state, true));
        assertFalse(MobModels.admitLivingLook(state, false)); // nonliving, horizontal or dead upstream
        state.pose = Pose.SLEEPING;
        assertFalse(MobModels.admitLivingLook(state, true));
        state.pose = Pose.STANDING;
        state.deathTime = 1;
        assertFalse(MobModels.admitLivingLook(state, true));
        state.deathTime = 0;
        state.isUpsideDown = true;
        assertFalse(MobModels.admitLivingLook(state, true));
        state.isUpsideDown = false;
        state.isAutoSpinAttack = true;
        assertFalse(MobModels.admitLivingLook(state, true));
        state.isAutoSpinAttack = false;
        state.yRot = Float.NaN;
        assertFalse(MobModels.admitLivingLook(state, true));
        state.yRot = 0;
        state.xRot = Float.NEGATIVE_INFINITY;
        assertFalse(MobModels.admitLivingLook(state, true));
        state.xRot = 0;
        assertTrue(MobModels.admitLivingLook(state, true));
    }

    @Test void actualHandAttachmentInheritsLookedParentWithNoExtraTransform() {
        var json = model();
        json.getAsJsonArray("parts").get(0).getAsJsonObject().add("rotation", JsonParser.parseString("[0,0,0]"));
        json.getAsJsonObject("keyframes").add("still", JsonParser.parseString("""
                [{"ticks":4,"transforms":[{"operation":"move","part":"body","value":[16,0,0]}]}]
                """));
        json.remove("cycles");
        json.remove("baby_bone_scales");
        json.add("look_transforms", JsonParser.parseString("""
                [{"part":"body","yaw_gain":1,"pitch_gain":0,"yaw_limit_degrees":90,"pitch_limit_degrees":0}]
                """));
        var d = MobModels.parse(json);
        for (boolean admitted : new boolean[]{true, false, true}) {
            var f = new MobModels.Frame(d, d.texture(), null, "still", 4, 0, 0, 120, 0, false,
                    null, "", Map.of(), "", null, 0, null, List.of(), 0, Float.NaN, admitted);
            for (var pass : List.of(f, f.forMaterial("second"), f)) {
                d.model().setupAnim(pass);
                var pose = new PoseStack();
                assertTrue(MobEquipmentAnchors.applyPose(d.model(), d.equipmentAnchors().getFirst(), pose));
                var point = pose.last().pose().transformPosition(new Vector3f());
                assertEquals(admitted ? 1f : 2f, point.x, .0001f);
                assertEquals(0f, point.y, .0001f);
                assertEquals(admitted ? -1f : 0f, point.z, .0001f);
            }
        }
        json.add("hidden", JsonParser.parseString("[\"body\"]"));
        var hidden = MobModels.parse(json);
        var f = new MobModels.Frame(hidden, hidden.texture(), null, "still", 4, 0, 0, 90, 0, false,
                null, "", Map.of(), "", null, 0, null, List.of(), 0, Float.NaN, true);
        hidden.model().setupAnim(f);
        assertFalse(MobEquipmentAnchors.applyPose(hidden.model(), hidden.equipmentAnchors().getFirst(), new PoseStack()));
    }

    @Test void declarationRequiresKnownUniqueBoundedBonesAndNumbers() {
        assertTrue(RigLookTransforms.parse(new JsonObject(), Set.of("body"), null).isEmpty());
        for (String invalid : List.of("null", "true", "{}", "[]", "[null]", "[3]",
                "[" + LOOK + "," + LOOK + "]",
                "[" + LOOK.replace("\"body\"", "\"missing\"") + "]",
                "[" + LOOK.replace("\"body\"", "1") + "]",
                "[" + LOOK.replace("\"pitch_gain\":0.5,", "") + "]",
                "[" + LOOK.replace("\"pitch_gain\":0.5", "\"extra\":0,\"pitch_gain\":0.5") + "]",
                "[" + LOOK.replace("-1.5", "-4.00000001") + "]",
                "[" + LOOK.replace("0.5", "4.00000001") + "]",
                "[" + LOOK.replace("0.5", "1e999") + "]",
                "[" + LOOK.replace("0.5", "\"0.5\"") + "]",
                "[" + LOOK.replace("0.5", "false") + "]",
                "[" + LOOK.replace(":45", ":-1") + "]",
                "[" + LOOK.replace(":45", ":180.00000001") + "]")) {
            var json = model();
            json.add("look_transforms", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json), invalid);
        }
        var valid = model();
        valid.add("look_transforms", JsonParser.parseString("[" + LOOK.replace("-1.5", "-4")
                .replace("0.5", "4").replace(":45", ":180").replace(":15", ":0") + "]"));
        assertDoesNotThrow(() -> MobModels.parse(valid));
        assertThrows(IllegalArgumentException.class, () ->
                RigLookTransforms.parse(valid, Set.of("body"), "body"));

        var many = new JsonObject();
        var rows = new com.google.gson.JsonArray();
        var bones = new java.util.HashSet<String>();
        for (int i = 0; i < 65; i++) {
            String bone = "body" + i;
            bones.add(bone);
            rows.add(JsonParser.parseString(LOOK.replace("\"body\"", "\"" + bone + "\"")));
        }
        many.add("look_transforms", rows);
        assertThrows(IllegalArgumentException.class, () -> RigLookTransforms.parse(many, bones, null));
    }
}
