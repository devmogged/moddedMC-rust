package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ManagedSlotStyles;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;

@Mixin(AbstractContainerScreen.class)
abstract class ManagedSlotStylesMixin implements ManagedSlotStyles.View {
    @Unique private ManagedSlotStyles moddedmc$slotStyles;

    @Override public void moddedmc$attachSlotStyles(ManagedSlotStyles.Open open) {
        moddedmc$slotStyles = new ManagedSlotStyles(open);
    }

    @Override public ManagedSlotStyles moddedmc$slotStyles() { return moddedmc$slotStyles; }
}
