package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.model.geom.ModelPart;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class MobClipsTest {
    private final ModelPart arm = new ModelPart(List.of(), Map.of());
    private final ModelPart head = new ModelPart(List.of(), Map.of());
    private final ModelPart root = new ModelPart(List.of(), Map.of("arm", arm, "head", head));
    private final Map<String, ModelPart> parts = Map.of("root", root, "head", head, "arm", arm);
    private final JsonObject data = JsonParser.parseString("""
            {
              "root":"root","look":{"bone":"head","yaw":30,"pitch":25},
              "clips":{
                "idle":{"length":1,"loop":true,"channels":[
                  {"bone":"arm","target":"POSITION","frames":[
                    [0,0,0,0,"LINEAR"],[1,2,4,6,"LINEAR"]]},
                  {"bone":"arm","target":"ROTATION","frames":[
                    [0,0,0,0,"LINEAR"],[1,90,0,0,"CATMULLROM"]]},
                  {"bone":"root","target":"SCALE","frames":[[0,1,2,1,"LINEAR"]]}
                ]},
                "swing":{"length":0.5,"loop":false,"channels":[
                  {"bone":"arm","target":"ROTATION","frames":[
                    [0,0,0,0,"LINEAR"],[0.25,0,30,0,"LINEAR"],[0.75,0,90,0,"LINEAR"]]}
                ]}
              }
            }
            """).getAsJsonObject();

    private MobModels.Frame frame(String pose, float ticks, float speed) {
        return new MobModels.Frame(null, null, null, pose, ticks, 4, speed, 72, -40, false, null, "");
    }

    @Test void bakesNestedBonesAndLoopsInServerTicks() {
        var clips = MobClips.read(data, parts);
        clips.apply(frame("", 30, 0));
        assertEquals(1, arm.x, 0.0001);
        assertEquals(-2, arm.y, 0.0001);
        assertEquals(3, arm.z, 0.0001);
        assertEquals(Math.PI / 4, arm.xRot, 0.0001);
        assertEquals(2, root.yScale, 0.0001);
        assertEquals(Math.toRadians(30), head.yRot, 0.0001);
        assertEquals(Math.toRadians(-25), head.xRot, 0.0001);
    }

    @Test void walkUsesVanillaSpeedAndTheAttackPlaysOnItsOwn() {
        data.add("walk", JsonParser.parseString("""
                {"clip":"swing","stride":1,"intensity":2}
                """));
        var clips = MobClips.read(data, parts);
        clips.apply(frame("idle", 0, 0.25f));
        assertEquals(Math.toRadians(12), arm.yRot, 0.0001);
        arm.resetPose();
        clips.apply(frame("swing", 10, 1));
        assertEquals(Math.toRadians(60), arm.yRot, 0.0001);
        assertEquals(0, arm.x, 0.0001);
    }

    @Test void authoredScaleIsAppliedAroundTheBoneAfterItsAnimatedScale() {
        data.addProperty("root_scale", 1.25f);
        data.getAsJsonObject("look").addProperty("pitch_min", 25);
        data.getAsJsonObject("look").addProperty("pitch", -25);
        var clips = MobClips.read(data, parts);
        clips.apply(frame("idle", 1, 0));
        assertEquals(1.25f, root.xScale);
        assertEquals(1.25f, root.yScale);
        assertEquals(1.25f, root.zScale);
        assertEquals(Math.toRadians(25), head.xRot, 0.0001);
        var high = new MobModels.Frame(null, null, null, "idle", 0, 0, 0, 0, 25, false, null, "");
        clips.apply(high);
        assertEquals(Math.toRadians(-25), head.xRot, 0.0001);
        data.addProperty("root_scale", 0);
        assertThrows(IllegalArgumentException.class, () -> MobClips.read(data, parts));
    }

    @Test void opacityFollowsTheNamedPoseInWholeServerTicks() {
        var layer = JsonParser.parseString("""
                {"opacity":0,"pose_opacity":{"swing":[[2,0],[7,0.5],[20,0.5],[25,0]]}}
                """).getAsJsonObject();
        var opacity = MobOpacity.read(layer, Set.of("swing", "idle"));
        assertEquals(0, opacity.alpha("idle", 10));
        assertEquals(0, opacity.alpha("swing", 1));
        assertEquals(51, opacity.alpha("swing", 4.9f));
        assertEquals(127, opacity.alpha("swing", 7));
        assertEquals(127, opacity.alpha("swing", 20));
        assertEquals(0, opacity.alpha("swing", 26));
        assertEquals(255, MobOpacity.read(new JsonObject(), Set.of()).alpha("idle", 0));
        assertThrows(IllegalArgumentException.class, () -> MobOpacity.read(layer, Set.of("idle")));
        for (String track : List.of("[]", "[[0,2]]", "[[1,1],[1,0]]", "[[0.5,1]]", "[[12001,1]]")) {
            layer.getAsJsonObject("pose_opacity").add("swing", JsonParser.parseString(track));
            assertThrows(IllegalArgumentException.class, () -> MobOpacity.read(layer, Set.of("swing")));
        }
    }

    @Test void rejectsUnknownBonesAndDecreasingTimes() {
        assertNull(MobClips.read(null, parts));
        var channel = data.getAsJsonObject("clips").getAsJsonObject("idle")
                .getAsJsonArray("channels").get(0).getAsJsonObject();
        channel.addProperty("bone", "missing");
        assertThrows(IllegalArgumentException.class, () -> MobClips.read(data, parts));
        channel.addProperty("bone", "arm");
        channel.add("frames", JsonParser.parseString("""
                [[1,0,0,0,"LINEAR"],[0,0,0,0,"LINEAR"]]
                """));
        assertThrows(IllegalArgumentException.class, () -> MobClips.read(data, parts));
    }
}
