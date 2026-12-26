package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonParser;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

final class MobLoopPoseTest {
    private static final String MODEL = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/panel.png"],
             "parts":[{"name":"panel","pivot":[0,2,0],"rotation":[0,0.25,0],"cubes":[
                {"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]}],
             "keyframes":{"repeat":[
                {"ticks":4,"transforms":[
                    {"operation":"rotate","part":"panel","value":[0,1,0]},
                    {"operation":"move","part":"panel","value":[0,2,0]},
                    {"operation":"scale","part":"panel","value":[1,2,1]}]},
                {"ticks":6,"transforms":[
                    {"operation":"rotate","part":"panel","value":[0,-0.5,0]},
                    {"operation":"move","part":"panel","value":[0,-1,0]},
                    {"operation":"scale","part":"panel","value":[1,0.5,1]}]}],
                "empty":[]},
             "materials":{"second":{"texture":"example:textures/entity/panel.png",
                   "mode":"cutout","parts":["panel"]}}}
            """;

    private static com.google.gson.JsonObject model() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        var clips = json.getAsJsonObject("keyframes");
        clips.add("finite", clips.get("repeat").deepCopy());
        clips.add("held", clips.get("repeat").deepCopy());
        json.add("hold_final_poses", JsonParser.parseString("[\"held\"]"));
        return json;
    }

    private static MobModels.Definition looping() {
        var json = model();
        json.add("loop_poses", JsonParser.parseString("[\"repeat\"]"));
        return MobModels.parse(json);
    }

    private static MobModels.Frame frame(MobModels.Definition d, String pose, float age) {
        return new MobModels.Frame(d, d.texture(), null, pose, age, 0, 0, 0, 0, false, null, "");
    }

    private static void assertPose(MobModels.Frame frame, float yaw, float y, float scale) {
        var model = frame.definition().model();
        model.setupAnim(frame);
        var panel = model.root().getChild("panel");
        assertEquals(yaw, panel.yRot, .0001f);
        assertEquals(y, panel.y, .0001f);
        assertEquals(scale, panel.yScale, .0001f);
    }

    private static void assertSample(MobModels.Frame frame, int index, float progress, float keyframe) {
        var sample = frame.definition().model().animationSample(frame);
        assertEquals(10, sample.duration());
        assertEquals(index, sample.index());
        assertEquals(progress, sample.progress(), .00001f);
        assertEquals(keyframe, sample.keyframeProgress(), .00001f);
    }

    @Test void loopRepeatsActualKeyframeTransformsAndWrapsContinuously() {
        var d = looping();
        // Last authored transform is the previous frame for the first segment.
        for (float age : new float[]{0f, 10f, 20f, 1000f}) {
            var f = frame(d, "repeat", age);
            assertSample(f, 0, 0, 0);
            assertPose(f, -.25f, 1f, .5f);
        }
        var beforeWrap = frame(d, "repeat", 9.999f);
        assertSample(beforeWrap, 1, .9999f, 5.999f / 6f);
        assertPose(beforeWrap, -.25f, 1f, .5f);

        float eased = (float) Math.sin(Math.PI / 4);
        for (float age : new float[]{2f, 12f, 102f}) {
            var f = frame(d, "repeat", age);
            assertSample(f, 0, .2f, .5f);
            assertPose(f, -.25f + 1.5f * eased, 1f + 3f * eased, .5f + 1.5f * eased);
        }
        var firstEndpoint = frame(d, "repeat", 4f);
        assertSample(firstEndpoint, 1, .4f, 0);
        assertPose(firstEndpoint, 1.25f, 4f, 2f);
    }

    @Test void largeSynchronizedAgeAndMaterialPassesKeepOneCycleClock() {
        var d = looping();
        var nativeModel = d.model();
        for (long age : new long[]{16_777_217L, Long.MAX_VALUE}) {
            float delta = .75f;
            float elapsed = age + delta;
            float cycle = nativeModel.cycleAge("repeat", age, delta);
            assertEquals(7.75f, cycle);
            var f = new MobModels.Frame(d, d.texture(), null, "repeat", elapsed, 0, 0, 0, 0, false,
                    null, "", Map.of(), "", null, 0, null, List.of(), Float.NaN, cycle);
            var layer = f.forMaterial("second");
            float eased = (float) Math.sin(Math.PI * .5 * 3.75 / 6);
            for (var pass : List.of(f, layer, f)) {
                assertEquals(elapsed, pass.age());
                assertEquals(7.75f, pass.loopAge());
                assertSample(pass, 1, .775f, .625f);
                assertPose(pass, 1.25f - 1.5f * eased, 4f - 3f * eased, 2f - 1.5f * eased);
            }
        }
        assertEquals(0f, nativeModel.cycleAge("repeat", 9, 1));
        assertEquals(0f, nativeModel.cycleAge("repeat", 11, Float.NaN));
        assertTrue(Float.isNaN(nativeModel.cycleAge("held", Long.MAX_VALUE, .5f)));
        for (float age : new float[]{-1f, Float.NaN, Float.POSITIVE_INFINITY}) {
            var f = frame(d, "repeat", age);
            assertSample(f, 0, 0, 0);
            assertPose(f, -.25f, 1f, .5f);
        }
    }

    @Test void finiteAndHeldClipsKeepTheirExistingResultsWithOrWithoutLoops() {
        float eased = (float) Math.sin(Math.PI / 4);
        for (var d : List.of(MobModels.parse(model()), looping())) {
            var finite = frame(d, "finite", 2f);
            assertSample(finite, 0, .2f, .5f);
            assertPose(finite, .25f + eased, 2f + 2f * eased, 1f + eased);
            for (float age : new float[]{10f, 100f}) {
                var ended = frame(d, "finite", age);
                var sample = d.model().animationSample(ended);
                assertEquals(-1, sample.index());
                assertEquals(10, sample.duration());
                assertEquals(1f, sample.progress());
                assertNull(sample.keyframeProgress());
                assertPose(ended, .25f, 2f, 1f);
                var held = frame(d, "held", age);
                assertEquals(sample, d.model().animationSample(held));
                assertPose(held, -.25f, 1f, .5f);
            }
        }
        var undeclared = MobModels.parse(model());
        assertPose(frame(undeclared, "repeat", 20f), .25f, 2f, 1f);
    }

    @Test void loopDeclarationMustNameUniqueNonemptyNonHeldClips() {
        for (String invalid : new String[]{"null", "true", "3", "{}", "\"repeat\"", "[]",
                "[3]", "[true]", "[null]", "[\"missing\"]", "[\"\"]", "[\"empty\"]",
                "[\"held\"]", "[\"repeat\",\"repeat\"]"}) {
            var json = model();
            json.add("loop_poses", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json), invalid);
        }
        var valid = model();
        valid.add("loop_poses", JsonParser.parseString("[\"repeat\",\"finite\"]"));
        assertDoesNotThrow(() -> MobModels.parse(valid));
    }
}
