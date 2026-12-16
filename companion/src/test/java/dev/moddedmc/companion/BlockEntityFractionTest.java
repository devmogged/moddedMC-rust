package dev.moddedmc.companion;

import java.util.List;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.world.item.component.CustomModelData;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;

class BlockEntityFractionTest {
    @Test
    void readsOnlyTheNativePayloadAndTheSelectedCapacity() {
        var property = new BlockEntityFraction("amount", 1, 1f);
        var model = new CustomModelData(List.of(1000f, 2000f), List.of(), List.of(), List.of());
        var wire = new CompoundTag();
        wire.putLong("amount", 250);
        assertEquals(1f, property.fraction(wire, model));
        var saved = new CompoundTag();
        wire.put("moddedmc:native_block_entity_data", saved);
        saved.putLong("amount", 0);
        assertEquals(1f, property.fraction(wire, model));
        saved.putLong("amount", 600);
        assertEquals(0.3f, property.fraction(wire, model));
        assertEquals(1f, property.fraction(wire, CustomModelData.EMPTY));
        saved.putLong("amount", Long.MAX_VALUE);
        assertEquals(1f, property.fraction(wire, model));
    }
}
