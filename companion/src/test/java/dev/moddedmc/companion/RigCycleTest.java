package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonParser;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.Test;

final class RigCycleTest {
    private static final RigCycle.Cosine COS = x -> (float) Math.cos(x);
    private static final String IDLE = """
            {"part":"panel","axis":"yaw","clock":"entity","frequency":1,"amplitude":0.25,
             "phase":0,"bias":0,"inverted":false}
            """;
    private static final String WALK = """
            {"part":"panel","axis":"yaw","clock":"stride","frequency":2,"amplitude":0.4,
             "phase":0,"bias":0,"inverted":true}
            """;

    private static List<RigCycle> parse(String data) {
        return RigCycles.parse(JsonParser.parseString(data).getAsJsonObject(), Set.of("panel"), null);
    }

    @Test void separateClocksAndFiniteSamples() {
        var idle = new RigCycle("panel", RigCycle.Axis.PITCH, RigCycle.Clock.ENTITY, 1, .25f, 0, .1f, false);
        assertEquals(.35f, idle.sample(0, 18, 0, COS), .00001f);
        assertEquals(-.15f, idle.sample((float) Math.PI, 0, .6f, COS), .00001f);
        assertEquals(.35f, idle.sample(0, 700, .8f, COS), .00001f);
        assertEquals(0f, idle.sample(Float.NaN, 0, 1, COS));

        var stride = parse("{\"cycles\":[" + WALK + "]}").getFirst();
        assertEquals(0f, stride.sample(100, 13, 0, COS));
        assertEquals(-.2f, stride.sample(42, 0, .5f, COS), .00001f);
        assertEquals(stride.sample(0, 2, .5f, COS), stride.sample(800, 2, .5f, COS));
        assertEquals(0f, stride.sample(0, 2, -1, COS));
        assertEquals(0f, stride.sample(0, 2, Float.POSITIVE_INFINITY, COS));

        var bounce = new RigCycle("panel", RigCycle.Axis.BOUNCE_Y, RigCycle.Clock.STRIDE, 1, 2, 0, 0, false);
        assertEquals(-1f, bounce.sample(5, (float) Math.PI / 2, .5f, COS), .00001f);
        assertEquals(0f, bounce.sample(5, Float.NaN, .5f, COS));
        var overflow = new RigCycle("panel", RigCycle.Axis.ROLL, RigCycle.Clock.STRIDE, 32, 16, 0, 16, false);
        assertEquals(0f, overflow.sample(0, Float.MAX_VALUE, 1, COS));
        assertEquals(0f, overflow.sample(0, 0, Float.MAX_VALUE, COS));
        assertEquals(0f, idle.sample(0, 0, 0, phase -> Float.NaN));
    }

    private static final String BAKED = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/panel.png"],
             "keyframes":{"hold":[{"ticks":4,"transforms":[
               {"operation":"rotate","part":"panel","value":[0,0.1,0]},
               {"operation":"scale","part":"panel","value":[1,1.2,1]}]}]},
             "hold_final_poses":["hold"],
             "parts":[{"name":"panel","pivot":[0,2,0],"rotation":[0,0.25,0],"cubes":[
                {"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]}],
             "materials":{"second":{"texture":"example:textures/entity/panel.png","mode":"cutout","parts":["panel"]}}}
            """;

    private static MobModels.Frame frame(MobModels.Definition d, boolean baby, float entityAge,
                                         float stride, float amount, Map<String, MobPresentation.PartTransform> network) {
        return new MobModels.Frame(d, d.texture(), null, "hold", 4, stride, amount, 0, 0, baby,
                null, "", network, "", null, 500, null, List.of(), entityAge);
    }

    @Test void actualModelPreservesPriorPoseBabyFactorsAndNetworkAcrossMaterialPasses() {
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        json.add("baby_bone_scales", JsonParser.parseString("{\"panel\":[1,1.5,1]}"));
        var zero = new MobPresentation.Vector(0, 0, 0);
        var network = Map.of("panel", new MobPresentation.PartTransform(new MobPresentation.Vector(0, 3, 0),
                new MobPresentation.Vector(0, .2f, 0), new MobPresentation.Vector(1, .5f, 1), true));
        var plain = MobModels.parse(json);
        var unchanged = plain.model().root().getChild("panel");
        plain.model().setupAnim(frame(plain, true, 0, 0, .5f, network));
        assertEquals(.55f, unchanged.yRot, .0001f); // baked + held final keyframe + network
        assertEquals(.9f, unchanged.yScale, .0001f); // existing baby + animation + network
        assertEquals(5f, unchanged.y, .0001f);

        json.add("cycles", JsonParser.parseString("[" + IDLE + "," + WALK + "]"));
        var d = MobModels.parse(json);
        var part = d.model().root().getChild("panel");
        var movingBaby = frame(d, true, 0, 0, .5f, network);
        var movingAdult = frame(d, false, 0, 0, .5f, network);
        for (var pass : List.of(movingBaby, movingBaby.forMaterial("second"), movingAdult,
                movingAdult.forMaterial("second"), movingBaby)) {
            d.model().setupAnim(pass);
            assertEquals(.60f, part.yRot, .0003f); // .55 + .25 idle - .20 stride
            assertEquals(pass.baby() ? .9f : .6f, part.yScale, .0001f);
            assertEquals(5f, part.y, .0001f);
            assertTrue(part.visible);
        }
        var still = frame(d, true, 0, 88, 0, network);
        d.model().setupAnim(still);
        assertEquals(.80f, part.yRot, .0003f); // stationary stays on its entity clock
        var later = frame(d, true, (float) Math.PI, 88, 0, network).forMaterial("second");
        assertEquals((float) Math.PI, later.entityAge());
        d.model().setupAnim(later);
        assertEquals(.30f, part.yRot, .0003f); // same pose age but advanced sampled entity clock
        assertEquals(.9f, part.yScale, .0001f);

        var legacy = new MobModels.Frame(d, d.texture(), null, "hold", 4, 0, 0, 0, 0, true,
                null, "", network, "", null, 500, null, List.of());
        assertTrue(Float.isNaN(legacy.entityAge()));
        d.model().setupAnim(legacy);
        assertEquals(.55f, part.yRot, .0001f); // no supplied living clock, and zero stride
        d.model().setupAnim(frame(d, true, 0, 0, 0, Map.of("panel",
                new MobPresentation.PartTransform(zero, zero, new MobPresentation.Vector(1, 1, 1), false))));
        assertFalse(part.visible);
        d.model().setupAnim(movingBaby);
        assertTrue(part.visible);

        json.add("cycles", JsonParser.parseString("[]"));
        var empty = MobModels.parse(json);
        empty.model().setupAnim(frame(empty, true, 0, 0, .5f, network));
        assertEquals(.55f, empty.model().root().getChild("panel").yRot, .0001f);
    }

    @Test void signedVerticalCyclesKeepPhaseAndBias() {
        var row = WALK.replace("yaw", "sine_y").replace("true", "false")
                .replace("\"bias\":0", "\"bias\":-0.4");
        var cycle = parse("{\"cycles\":[" + row + "]}").getFirst();
        assertEquals(-.2f, cycle.sample(4, 0, .5f, COS), .00001f);
        assertEquals(0f, cycle.sample(4, (float) Math.PI / 4, .5f, COS), .00001f);
        assertEquals(-.4f, cycle.sample(4, (float) (3 * Math.PI / 4), .5f, COS), .00001f);
        assertEquals(0f, cycle.sample(4, 8, 0, COS));
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        json.add("cycles", JsonParser.parseString("[" + row + "]"));
        var d = MobModels.parse(json);
        var panel = d.model().root().getChild("panel");
        d.model().setupAnim(frame(d, false, 4, 0, .5f, Map.of()));
        assertEquals(1.8f, panel.y, .0001f);
        d.model().setupAnim(frame(d, false, 4, 0, 0, Map.of()));
        assertEquals(2f, panel.y, .0001f);
    }

    @Test void exactChannelsAndBoundsFailClosed() {
        assertTrue(parse("{}").isEmpty());
        assertTrue(parse("{\"cycles\":[]}").isEmpty());
        assertEquals(2, parse("{\"cycles\":[" + IDLE + "," + WALK + "]}").size());
        for (String invalid : List.of("{\"cycles\":null}", "{\"cycles\":{}}", "{\"cycles\":[null]}", "{\"cycles\":[1]}")) {
            assertThrows(IllegalArgumentException.class, () -> parse(invalid), invalid);
        }
        for (String replacement : List.of(
                IDLE.replace("panel", "unknown"), IDLE.replace("\"panel\"", "1"),
                IDLE.replace("\"amplitude\":0.25", "\"amplitude\":99"),
                IDLE.replace("\"frequency\":1", "\"frequency\":33"),
                IDLE.replace("\"frequency\":1", "\"frequency\":1e999"),
                IDLE.replace("\"phase\":0", "\"phase\":\"0\""),
                IDLE.replace("false", "\"false\""), IDLE.replace("yaw", "unknown"),
                IDLE.replace("entity", "system"), IDLE.replace("\"inverted\":false", "\"unexpected\":5"),
                WALK.replace("yaw", "bounce_y"), IDLE + "," + IDLE)) {
            assertThrows(IllegalArgumentException.class, () -> parse("{\"cycles\":[" + replacement + "]}"), replacement);
        }
        assertThrows(IllegalArgumentException.class,
                () -> parse("{\"cycles\":[" + String.join(",", java.util.Collections.nCopies(65, IDLE)) + "]}"));
    }

    @Test void generatedScatterTemplateCannotReceiveANewCycleButLegacyRemainsValid() {
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        json.add("scatter", JsonParser.parseString("""
                {"part":"panel","prefix":"panel_copy_","first":1,"limit":2,
                 "frequency":[0,0,0],"phase":[0,0,0]}
                """));
        assertEquals("panel", MobModels.parse(json).scatter().part());
        json.add("cycles", JsonParser.parseString("[" + IDLE + "]"));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }
}
