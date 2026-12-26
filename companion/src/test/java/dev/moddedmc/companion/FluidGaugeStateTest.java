package dev.moddedmc.companion;

import net.minecraft.nbt.CompoundTag;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class FluidGaugeStateTest {
    private static CompoundTag state(String fluid, int amount, int capacity) {
        var tag = new CompoundTag();
        tag.putInt("fluid_gauge_version", 1);
        tag.putInt("plain_fluid", 1);
        tag.putString("fluid_id", fluid);
        tag.putInt("amount", amount);
        tag.putInt("capacity", capacity);
        return tag;
    }

    @Test
    void usesReleasedTruncationAndRetainsOverCapacityAmount() {
        var water = FluidGaugeState.read(state("minecraft:water", 1000, 8000));
        assertNotNull(water);
        assertEquals(11, water.filledHeight(88));
        assertEquals("1,000 / 8,000 mB", water.amountText());
        assertEquals("1,000 mB out of 8,000 mB", water.capacityText());
        var over = FluidGaugeState.read(state("minecraft:lava", 9250, 6000));
        assertNotNull(over);
        assertEquals(88, over.filledHeight(88));
        assertEquals("9,250 / 6,000 mB", over.amountText());
        var empty = FluidGaugeState.read(state("", 0, 8000));
        assertNotNull(empty);
        assertEquals(0, empty.filledHeight(88));
    }

    @Test
    void unknownOrInconsistentMarkersKeepOrdinaryFallback() {
        assertNull(FluidGaugeState.read(new CompoundTag()));
        assertNull(FluidGaugeState.read(state("sophisticatedcore:xp_still", 20, 8000)));
        assertNull(FluidGaugeState.read(state("minecraft:water", 0, 8000)));
        assertNull(FluidGaugeState.read(state("", 1, 8000)));
        assertNull(FluidGaugeState.read(state("minecraft:lava", 1, 0)));
        assertNull(FluidGaugeState.read(state("minecraft:lava", -1, 8000)));
        var typedWater = state("minecraft:water", 1000, 8000);
        typedWater.putInt("plain_fluid", 0);
        assertNull(FluidGaugeState.read(typedWater));
    }
}
