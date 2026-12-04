package dev.moddedmc.testkit;

import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class SpatialProbesTest {
    @Test void reportsActualFaceAndDistanceFromPickOrigin() {
        var hit = new BlockHitResult(new Vec3(4, 2, 3), Direction.WEST, new BlockPos(4, 2, 3), false);
        var sample = SpatialProbes.target(hit, new Vec3(1, 2, 3));
        assertEquals("block", sample.get("type").getAsString());
        assertEquals("west", sample.get("face").getAsString());
        assertEquals(3, sample.get("distance").getAsDouble(), 1e-9);
        assertTrue(SpatialProbes.target(hit, null).get("distance").isJsonNull());
        assertNull(SpatialProbes.target(BlockHitResult.miss(Vec3.ZERO, Direction.UP, BlockPos.ZERO), Vec3.ZERO));
    }
}
