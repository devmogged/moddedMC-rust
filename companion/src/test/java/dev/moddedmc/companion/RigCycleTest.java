package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonParser;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.Test;

final class RigCycleTest {
    private static final RigCycle.Cosine COS = x -> (float) Math.cos(x);
    private static final String CHANNEL = """
            {"part":"fin","axis":"yaw","clock":"stride","frequency":3,"amplitude":0.6,
             "phase":1,"bias":0.1,"inverted":true}
            """;
    static List<RigCycle> parse(String data) {
        return RigCycles.parse(JsonParser.parseString(data).getAsJsonObject(), Set.of("fin"));
    }

    @Test void ageDrivesIdleIndependentlyOfLocomotionAndStrideDrivesMovingParts() {
        var idle = new RigCycle("fin", RigCycle.Axis.PITCH, RigCycle.Clock.ENTITY, .15f, .3f, 0, 0, false);
        var reversed = new RigCycle("fin", RigCycle.Axis.PITCH, RigCycle.Clock.ENTITY, .15f, .3f, 0, 0, true);
        assertEquals(.3, idle.sample(0, 5, 0, COS), .00001);
        assertEquals(-.3, reversed.sample(0, 80, .6f, COS), .00001);
        assertEquals(-.3, idle.sample((float)(Math.PI / .15), 22, .4f, COS), .00001);
        var stride = parse("{\"cycles\":[" + CHANNEL + "]}").getFirst();
        assertEquals(0, stride.sample(100, 0, 0, COS), .00001);
        assertEquals(-(.6 * Math.cos(1) + .1) * .5, stride.sample(0, 0, .5f, COS), .00001);
        assertEquals(stride.sample(0, 2, .75f, COS), stride.sample(800, 2, .75f, COS));
        var bounce = new RigCycle("fin", RigCycle.Axis.BOUNCE_Y, RigCycle.Clock.STRIDE, 1.5f, 2.4f, 0, 0, false);
        assertEquals(-1.2, bounce.sample(14, (float)(Math.PI / 3), .5f, COS), .00001);
        assertEquals(-1.2, bounce.sample(14, (float)Math.PI, .5f, COS), .00001);
        assertEquals(0, bounce.sample(14, Float.NaN, .5f, COS), 0);
    }

    private static final String BAKED = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/fin.png"],"scale":1,"keyframes":{},
             "parts":[{"name":"fin","pivot":[0,2,0],"rotation":[0,0.25,0],"cubes":[
                {"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]}],
             "materials":{"glow":{"texture":"example:textures/entity/fin.png","mode":"cutout","parts":["fin"]}}}
            """;

    private static MobModels.Frame frame(MobModels.Definition d, float age, float stride, float amount,
                                         Map<String, MobPresentation.PartTransform> network) {
        return new MobModels.Frame(d, d.texture(), null, "", 99, stride, amount, 0, 0, false,
                null, "", network, "", null, 500, null, List.of(), age);
    }

    @Test void sameFrameMaterialPassDoesNotAccumulateAndNoCycleLeavesBakedPoseAlone() {
        var json = JsonParser.parseString(BAKED).getAsJsonObject();
        var zero = new MobPresentation.Vector(0, 0, 0);
        var one = new MobPresentation.Vector(1, 1, 1);
        var delta = new MobPresentation.Vector(0, .2f, 0);
        var network = Map.of("fin", new MobPresentation.PartTransform(new MobPresentation.Vector(0, 3, 0), delta, one, true));
        var plain = MobModels.parse(json);
        var p = plain.model().root().getChild("fin");
        var noCycle = frame(plain, 7, 5, .4f, network);
        plain.model().setupAnim(noCycle);
        assertEquals(.45f, p.yRot, .0001f); // .25 baked + .20 submitted
        assertEquals(5f, p.y, .0001f); // 2 baked + 3 submitted
        plain.model().setupAnim(noCycle.forMaterial("glow"));
        assertEquals(.45f, p.yRot, .0001f);

        String idle = CHANNEL.replace("stride", "entity").replace("true", "false");
        json.add("cycles", JsonParser.parseString("[" + idle + "," + CHANNEL + "]"));
        var d = MobModels.parse(json); var part = d.model().root().getChild("fin");
        var moving = frame(d, 1, .5f, .6f, network);
        float idleOffset = (float)(.6 * Math.cos(4) + .1);
        float strideOffset = -(float)(.6 * Math.cos(2.5) + .1) * .6f;
        d.model().setupAnim(moving);
        assertEquals(.45f + idleOffset + strideOffset, part.yRot, .0003f);
        float sampled = part.yRot;
        var second = moving.forMaterial("glow");
        assertEquals(1f, second.entityAge());
        d.model().setupAnim(second);
        assertEquals(sampled, part.yRot, 0f); // same baked part, reset on each material
        assertEquals(5f, part.y, .0001f);
        d.model().setupAnim(frame(d, 1, 20, 0, network));
        assertEquals(.45f + idleOffset, part.yRot, .0003f);
        d.model().setupAnim(frame(d, 1, 20, 0, Map.of("fin",
                new MobPresentation.PartTransform(zero, zero, one, false))));
        assertFalse(part.visible);
    }

    @Test void legacyModelsHaveNoCyclesAndInvalidInputIsRejected() {
        assertTrue(parse("{}").isEmpty());
        for (String replacement : List.of(CHANNEL.replace("fin", "unknown"),
                CHANNEL.replace("0.6", "99"), CHANNEL.replace("true", "\"true\""),
                CHANNEL.replace("\"phase\":1", "\"phase\":\"1\""), CHANNEL.replace("yaw", "teleport"),
                CHANNEL.replace("stride", "system"), CHANNEL.replace("\"inverted\":true", "\"unexpected\":5"),
                CHANNEL + "," + CHANNEL)) {
            assertThrows(RuntimeException.class, () -> parse("{\"cycles\":[" + replacement + "]}"));
        }
        assertThrows(RuntimeException.class,
                () -> parse("{\"cycles\":[" + String.join(",", java.util.Collections.nCopies(65, CHANNEL)) + "]}"));
    }
}
