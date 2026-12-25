package dev.moddedmc.companion.mixin;

import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Set only the worn inventory screen's own native final panel height before init. */
@Mixin(AbstractContainerScreen.class)
public interface WornCargoScreenSize {
    @Mutable
    @Accessor("imageHeight")
    void moddedmc$wornImageHeight(int height);
}
