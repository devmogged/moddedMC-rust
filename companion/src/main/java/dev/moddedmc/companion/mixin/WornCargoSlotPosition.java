package dev.moddedmc.companion.mixin;

import net.minecraft.world.inventory.Slot;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Change only the worn player layout of an actual fresh native Slot. */
@Mixin(Slot.class)
public interface WornCargoSlotPosition {
    @Mutable
    @Accessor("y")
    void moddedmc$wornCargoY(int y);
}
