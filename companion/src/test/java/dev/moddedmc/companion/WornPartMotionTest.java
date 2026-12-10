package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

final class WornPartMotionTest {
    private static final String MESH = """
            {"size":[32,32],"root":{"children":{"head":{"children":{
              "mask":{"children":{"filter":{"pose":[0,0,0,0,0,0,1,1,1]}}}
            }}}},"armor_motion":[{"part":"head/mask","head_yaw_factor":-0.3},
              {"part":"head/mask/filter","scale_wave":{"frequency":0.05,
                "base":[1.1,1.1,1],"amplitude":[0.1,0.1,0.25],"phase":[0,0,1.5707963268],
                "static_on_armor_stand":true}}]}
            """;

    @Test
    void authoredChildMotionWrapsYawAndResetsScaleBetweenWearers() {
        var mesh = JsonParser.parseString(MESH).getAsJsonObject();
        var root = LayeredModel.bake(mesh);
        var motions = WornPartMotion.read(mesh, root);
        var mask = root.getChild("head").getChild("mask");
        var filter = mask.getChild("filter");
        for (var motion : motions) motion.apply((float) Math.toRadians(190), 0, 0, false);
        assertEquals(Math.toRadians(51), mask.yRot, 1e-6);
        assertEquals(1.1, filter.xScale, 1e-6);
        assertEquals(1.1, filter.yScale, 1e-6);
        assertEquals(1.25, filter.zScale, 1e-6);
        float quarter = (float) (Math.PI / 2 / 0.05);
        for (var motion : motions) motion.apply(0.5f, -0.5f, quarter, false);
        assertEquals(-0.3, mask.yRot, 1e-6);
        assertEquals(1.2, filter.xScale, 1e-6);
        assertEquals(1.2, filter.yScale, 1e-6);
        assertEquals(1, filter.zScale, 1e-6);
        for (var motion : motions) motion.apply(0, 0, quarter, true);
        assertEquals(0, mask.yRot, 1e-6);
        assertEquals(1, filter.xScale, 1e-6);
        assertEquals(1, filter.yScale, 1e-6);
        assertEquals(1, filter.zScale, 1e-6);
    }

    @Test
    void refusesMissingPartsAndInvalidScaleRanges() {
        for (String invalid : new String[]{MESH.replace("head/mask/filter", "head/unknown"),
                MESH.replace("[0.1,0.1,0.25]", "[2,0.1,0.25]"),
                MESH.replace("head/mask/filter", "head/mask")}) {
            var mesh = JsonParser.parseString(invalid).getAsJsonObject();
            assertThrows(IllegalArgumentException.class, () -> WornPartMotion.read(mesh, LayeredModel.bake(mesh)));
        }
    }
}
