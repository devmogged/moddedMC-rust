package dev.moddedmc.companion;

import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MeasurementToolsTest {
    private static final Identifier ITEM = Identifier.fromNamespaceAndPath("test", "ruler");

    @Test
    void rawAndInclusiveToolsDifferAtTheBoundary() {
        String descriptor = """
                {"version":%d,"anchor_key":"test:anchor","unset_y":-999,"max_distance":48}
                """;
        var legacy = MeasurementTools.parse(ITEM, descriptor.formatted(1));
        var inclusive = MeasurementTools.parse(ITEM, descriptor.formatted(2));
        assertNotNull(legacy);
        assertNotNull(inclusive);
        var end = new BlockPos(-20, 7, 20);
        int raw = legacy.reading(BlockPos.ZERO, end);
        assertEquals("48", legacy.label(raw));
        assertEquals(47, legacy.modelIndex(raw));
        int count = inclusive.reading(BlockPos.ZERO, end);
        assertEquals("48+", inclusive.label(count));
        assertEquals(48, inclusive.modelIndex(count));
        assertEquals(1, inclusive.modelIndex(inclusive.reading(end, end)));
    }

    @Test
    void longerRangesCycleModelsWithoutWrappingTheLabel() {
        var tool = new MeasurementTools.Tool(ITEM, "test:anchor", -999, 48,
                MeasurementTools.countingRange("100", 48), 0);
        assertEquals(48, tool.modelIndex(96));
        assertEquals(1, tool.modelIndex(97));
        assertEquals("97", tool.label(97));
        int capped = tool.reading(BlockPos.ZERO, new BlockPos(200, 0, 0));
        assertEquals("100+", tool.label(capped));
        assertEquals(4, tool.modelIndex(capped));
        assertEquals(48, MeasurementTools.countingRange("0", 48));
        assertEquals(48, MeasurementTools.countingRange("2147483648", 48));
    }
}
