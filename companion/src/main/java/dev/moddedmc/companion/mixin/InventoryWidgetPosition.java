package dev.moddedmc.companion.mixin;

import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

@Mixin(AbstractContainerScreen.class)
public interface InventoryWidgetPosition {
    @Accessor("leftPos") int moddedmc$left();
    @Accessor("topPos") int moddedmc$top();
    @Invoker("getHoveredSlot") SlotWidget moddedmc$hoveredSlot();
}
