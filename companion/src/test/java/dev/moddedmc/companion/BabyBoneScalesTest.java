package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonParser;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

final class BabyBoneScalesTest {
    private static final String BAKED = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/coat.png"],
             "keyframes":{"stretch":[{"ticks":4,"transforms":[
               {"operation":"scale","part":"leg","value":[1.2,1.4,0.8]}]}]},
             "hold_final_poses":["stretch"],
             "parts":[{"name":"head","pivot":[0,0,0],"rotation":[0,0,0],"cubes":[]},
                      {"name":"ear","parent":"head","pivot":[0,4,0],"rotation":[0,0,0],"cubes":[]},
                      {"name":"leg","pivot":[0,0,0],"rotation":[0,0,0],"cubes":[]}],
             "materials":{"snow":{"texture":"example:textures/entity/coat.png","mode":"cutout","parts":["head","leg"]}}}
            """;

    private static MobModels.Definition rig(String profile) {
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        if (profile != null) json.add("baby_bone_scales", JsonParser.parseString(profile));
        return MobModels.parse(json);
    }

    private static MobModels.Frame frame(MobModels.Definition rig, boolean baby) {
        return new MobModels.Frame(rig, rig.texture(), null, "", 0, 0, 0, 0, 0, baby, null, "");
    }

    private static MobModels.Frame stretched(MobModels.Definition rig, boolean baby,
                                              Map<String, MobPresentation.PartTransform> network) {
        return new MobModels.Frame(rig, rig.texture(), null, "stretch", 4, 0, 0, 0, 0,
                baby, null, "", network, "");
    }

    @Test void composesRootAndJointTransformsWithoutAccumulatingAcrossPasses() {
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        json.add("baby_transform", JsonParser.parseString("""
                {"scale":0.35,"translation":[0,2.25,0.125]}
                """));
        json.add("baby_bone_scales", JsonParser.parseString("""
                {"head":[1.35,1.35,1.35]}
                """));
        var rig = MobModels.parse(json);
        var child = frame(rig, true);
        var adult = frame(rig, false);
        var root = rig.model().root();
        for (var pass : List.of(child, child.forMaterial("snow"), adult, adult.forMaterial("snow"), child)) {
            rig.model().setupAnim(pass);
            assertEquals(pass.baby() ? 0.35f : 1f, root.xScale);
            assertEquals(root.xScale, root.yScale);
            assertEquals(root.xScale, root.zScale);
            assertEquals(0f, root.x);
            assertEquals(pass.baby() ? 12.6f : 0f, root.y, 0.00001f);
            assertEquals(pass.baby() ? 0.7f : 0f, root.z);
            assertEquals(pass.baby() ? 1.35f : 1f, root.getChild("head").xScale);
        }
        json.remove("baby_bone_scales");
        var onlyRoot = MobModels.parse(json);
        onlyRoot.model().setupAnim(frame(onlyRoot, true));
        assertEquals(0.35f, onlyRoot.model().root().yScale);
        assertEquals(1f, onlyRoot.model().root().getChild("head").xScale);
    }

    @Test void rejectsInvalidBabyRootTransforms() {
        for (String bad : List.of("null", "[]", "{}", "{\"translation\":[1,2,3]}",
                "{\"scale\":0,\"translation\":[0,0,0]}", "{\"scale\":1,\"translation\":[0,0]}",
                "{\"scale\":1,\"translation\":[0,0,1e999]}",
                "{\"scale\":1,\"translation\":[0,\"0\",0]}",
                "{\"scale\":1,\"translation\":[-17,0,0]}")) {
            var json = JsonParser.parseString(BAKED).getAsJsonObject();
            json.add("baby_transform", JsonParser.parseString(bad));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json), bad);
        }
    }

    @Test void resetsEveryPassAndNeverChangesAdultOrUnprofiledModels() {
        var rig = rig("{\"head\":[1.35,1.35,1.35],\"leg\":[1,1.45,1]}");
        var model = rig.model();
        var head = model.root().getChild("head");
        var leg = model.root().getChild("leg");
        var child = frame(rig, true);
        var adult = frame(rig, false);
        for (var pass : List.of(child, child.forMaterial("snow"), adult, adult.forMaterial("snow"), child)) {
            model.setupAnim(pass);
            assertEquals(pass.baby() ? 1.35f : 1f, head.xScale);
            assertEquals(head.xScale, head.yScale);
            assertEquals(head.xScale, head.zScale);
            assertEquals(1f, head.getChild("ear").yScale); // the child's own local pose is unchanged
            assertEquals(1f, leg.xScale);
            assertEquals(pass.baby() ? 1.45f : 1f, leg.yScale);
            assertEquals(1f, leg.zScale);
            assertEquals(1f, model.root().xScale);
            assertEquals(1f, model.root().yScale);
            assertEquals(1f, model.root().zScale);
        }
        for (var plain : List.of(rig(null), rig("{}"))) {
            plain.model().setupAnim(frame(plain, true));
            assertEquals(1f, plain.model().root().getChild("head").yScale);
            assertEquals(1f, plain.model().root().getChild("leg").yScale);
        }
    }

    @Test void keepsExistingAnimationNetworkScaleAndVisibilityAcrossMaterialPasses() {
        var rig = rig("{\"head\":[1.35,1.35,1.35],\"leg\":[1,1.45,1]}");
        var model = rig.model();
        var leg = model.root().getChild("leg");
        var head = model.root().getChild("head");
        var zero = new MobPresentation.Vector(0, 0, 0);
        var network = Map.of(
                "leg", new MobPresentation.PartTransform(zero, zero, new MobPresentation.Vector(2, 0.5f, 3), true),
                "head", new MobPresentation.PartTransform(zero, zero, new MobPresentation.Vector(2, 1, 1), false));
        var child = stretched(rig, true, network);
        var adult = stretched(rig, false, network);
        for (var pass : List.of(child, child.forMaterial("snow"), adult, adult.forMaterial("snow"), child)) {
            model.setupAnim(pass);
            // Exact existing final keyframe, then optional local factor, then existing network multiplier.
            assertEquals(2.4f, leg.xScale, 0.00001f);
            assertEquals(pass.baby() ? 1.015f : 0.7f, leg.yScale, 0.00001f);
            assertEquals(2.4f, leg.zScale, 0.00001f);
            assertEquals(pass.baby() ? 2.7f : 2f, head.xScale, 0.00001f);
            assertTrue(leg.visible);
            assertFalse(head.visible);
        }
        model.setupAnim(frame(rig, false));
        assertEquals(1f, leg.yScale);
        assertEquals(1f, head.xScale);
        assertTrue(head.visible);
        var plain = rig(null);
        plain.model().setupAnim(stretched(plain, true, network));
        assertEquals(0.7f, plain.model().root().getChild("leg").yScale, 0.00001f);
    }

    @Test void refusesOnlyAnExplicitFactorOnTheGeneratedScatterTemplate() {
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        json.getAsJsonArray("parts").add(JsonParser.parseString("""
                {"name":"grain","pivot":[0,0,0],"rotation":[0,0,0],
                 "cubes":[{"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]}
                """));
        json.add("scatter", JsonParser.parseString("""
                {"part":"grain","prefix":"grain_copy_","first":1,"limit":2,
                 "frequency":[0,0,0],"phase":[0,0,0]}
                """));
        var legacy = MobModels.parse(json);
        assertEquals("grain", legacy.scatter().part());
        legacy.model().setupAnim(frame(legacy, true));
        assertEquals(1f, legacy.model().root().getChild("grain").yScale);

        json.add("baby_bone_scales", JsonParser.parseString("{\"head\":[1.5,1.5,1.5]}"));
        var unrelated = MobModels.parse(json);
        unrelated.model().setupAnim(frame(unrelated, true));
        assertEquals(1.5f, unrelated.model().root().getChild("head").yScale);
        assertEquals(1f, unrelated.model().root().getChild("grain").yScale);

        json.add("baby_bone_scales", JsonParser.parseString("{\"grain\":[1,1.5,1]}"));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }

    @Test void requiresKnownBonesAndFinitePositiveBoundedNumericAxes() {
        for (String bad : List.of("null", "[]", "{\"tail\":[1,1,1]}", "{\"head\":null}",
                "{\"head\":[1,0,1]}", "{\"head\":[1,-1,1]}", "{\"head\":[1,17,1]}",
                "{\"head\":[1,1e999,1]}", "{\"head\":[1,1]}", "{\"head\":[1,\"1\",1]}",
                "{\"head\":[1,true,1]}")) {
            assertThrows(IllegalArgumentException.class, () -> rig(bad), bad);
        }
        var limit = rig("{\"head\":[16,1,1]}");
        limit.model().setupAnim(frame(limit, true));
        assertEquals(16f, limit.model().root().getChild("head").xScale);
    }
}
