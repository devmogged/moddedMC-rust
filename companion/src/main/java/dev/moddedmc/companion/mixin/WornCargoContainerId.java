package dev.moddedmc.companion.mixin;

import net.minecraft.world.inventory.AbstractContainerMenu;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Give the real freshly constructed native menu its server-offered sync ID. */
@Mixin(AbstractContainerMenu.class)
public interface WornCargoContainerId {
    @Mutable
    @Accessor("containerId")
    void moddedmc$wornContainerId(int id);
}
