package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.BooleanOp;
import net.minecraft.world.phys.shapes.Shapes;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;

class MeasurementToolsTest {
    @BeforeAll
    static void bootstrap() {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
    }

    @Test
    void highlightColorAcceptsNormalizedRgbaAndRejectsInvalidConfig() {
        int vanilla = 0x66000000;
        assertEquals(0xffff0080, MeasurementTools.rgba("1, 0, 0.5, 1", vanilla));
        assertEquals(0x0000ff00, MeasurementTools.rgba("0,1,0,0", vanilla));
        assertEquals(vanilla, MeasurementTools.rgba(null, vanilla));
        for (String invalid : new String[]{"", "1,0,0", "1,0,0,2", "NaN,0,0,1", "-1,0,0,1", "x,0,0,1"}) {
            assertEquals(vanilla, MeasurementTools.rgba(invalid, vanilla));
        }
    }

    @Test
    void rawDistanceCountsEndpointsOnlyInPresentationAndCapsWithoutOverflow() {
        assertEquals(0, MeasurementTools.distance(BlockPos.ZERO, BlockPos.ZERO, 48));
        assertEquals(9, MeasurementTools.distance(BlockPos.ZERO, new BlockPos(-2, 3, 4), 48));
        assertEquals(47, MeasurementTools.distance(BlockPos.ZERO, new BlockPos(47, 0, 0), 48));
        assertEquals(48, MeasurementTools.distance(BlockPos.ZERO, new BlockPos(48, 0, 0), 48));
        assertEquals(48, MeasurementTools.distance(new BlockPos(Integer.MIN_VALUE, 0, 0),
                new BlockPos(Integer.MAX_VALUE, 0, 0), 48));
    }

    @Test
    void pathTraversesXThenYThenZWithInclusiveEndpoints() {
        var anchor = new BlockPos(17, 65, -10);
        var target = new BlockPos(15, 68, -6);
        var expected = Shapes.or(
                Shapes.create(new AABB(-2, 0, 0, 1, 1, 1)),
                Shapes.create(new AABB(-2, 0, 0, -1, 4, 1)),
                Shapes.create(new AABB(-2, 3, 0, -1, 4, 5)));
        assertFalse(Shapes.joinIsNotEmpty(expected, MeasurementTools.path(anchor, target), BooleanOp.NOT_SAME));
        assertFalse(Shapes.joinIsNotEmpty(Shapes.block(), MeasurementTools.path(anchor, anchor), BooleanOp.NOT_SAME));
    }

    @Test
    void descriptorIsBoundToItsOwnItemNamespaceAndBoundedModelFamily() {
        var id = Identifier.parse("example:tool");
        var json = """
                {"version":1,"anchor_key":"example:anchor","unset_y":-999,"max_distance":48}
                """;
        var tool = MeasurementTools.parse(id, json);
        assertNotNull(tool);
        assertEquals(Identifier.parse("example:moddedmc/measurement/tool/48"), tool.variant(48));
        assertNull(MeasurementTools.parse(id, json.replace("example:anchor", "other:anchor")));
        assertNull(MeasurementTools.parse(id, json.replace("48", "129")));
        assertNull(MeasurementTools.parse(id, json.replace("48", "4.5")));
        assertNull(MeasurementTools.parse(id, json.replace("\"version\":1", "\"version\":2")));
    }
}
