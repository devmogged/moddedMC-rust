package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonParser;
import java.util.List;
import org.junit.jupiter.api.Test;

final class BabyBoneScalesTest {
    private static final String BAKED = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/coat.png"],"keyframes":{},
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
    @Test void resetsEveryPassAndNeverChangesAdultOrUnprofiledModels() {
        var rig = rig("{\"head\":[1.35,1.35,1.35],\"leg\":[1,1.45,1]}");
        var model = rig.model(); var head = model.root().getChild("head"); var leg = model.root().getChild("leg");
        var child = frame(rig, true); var adult = frame(rig, false);
        for (var pass : List.of(child, child.forMaterial("snow"), adult, adult.forMaterial("snow"), child)) {
            model.setupAnim(pass);
            assertEquals(pass.baby() ? 1.35f : 1f, head.xScale); assertEquals(head.xScale, head.yScale);
            assertEquals(head.xScale, head.zScale); assertEquals(1f, head.getChild("ear").yScale);
            assertEquals(1f, leg.xScale); assertEquals(pass.baby() ? 1.45f : 1f, leg.yScale); assertEquals(1f, leg.zScale);
            assertEquals(1f, model.root().yScale); // not the entity, carrier or an extra whole-model resize
        }
        var plain = rig(null); plain.model().setupAnim(frame(plain, true));
        assertEquals(1f, plain.model().root().getChild("head").yScale);
    }
    @Test void refusesUnknownBonesNonNumbersAndInvalidFactors() {
        for (String bad : List.of("null", "[]", "{\"tail\":[1,1,1]}", "{\"head\":[1,0,1]}",
                "{\"head\":[1,-1,1]}", "{\"head\":[1,17,1]}", "{\"head\":[1,1e999,1]}",
                "{\"head\":[1,1]}", "{\"head\":[1,\"1\",1]}")) {
            assertThrows(IllegalArgumentException.class, () -> rig(bad), bad);
        }
    }
}
