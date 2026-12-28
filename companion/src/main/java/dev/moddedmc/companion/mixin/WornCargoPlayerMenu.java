package dev.moddedmc.companion.mixin;

import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.InventoryMenu;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.gen.Accessor;

/** Temporary construction-only binding for the native player recipe book. */
@Mixin(Player.class)
public interface WornCargoPlayerMenu {
    @Mutable
    @Accessor("inventoryMenu")
    void moddedmc$wornInventoryMenu(InventoryMenu menu);
}
