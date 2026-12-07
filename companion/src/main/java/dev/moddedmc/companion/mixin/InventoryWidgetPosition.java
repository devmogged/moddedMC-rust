package dev.moddedmc.companion.mixin;

import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.world.inventory.Slot;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(AbstractContainerScreen.class)
public interface InventoryWidgetPosition {
    @Accessor("leftPos") int moddedmc$left();
    @Accessor("topPos") int moddedmc$top();
    @Accessor("hoveredSlot") Slot moddedmc$hoveredSlot();
}
