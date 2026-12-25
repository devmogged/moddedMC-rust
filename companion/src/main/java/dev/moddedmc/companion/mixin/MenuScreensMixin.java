package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.PackScreen;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.WideMenuCounts;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.MenuScreens;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.MenuType;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MenuScreens.class)
public abstract class MenuScreensMixin {
    @Inject(method = "create", at = @At("HEAD"), cancellable = true)
    private static void moddedmc$create(MenuType<?> type, Minecraft client, int syncId, Component title, CallbackInfo ci) {
        WideMenuCounts.clear();
        String insertion = title.getStyle().getInsertion();
        // A named native device is still the original menu, even when its visible
        // text happens to be the same as a legacy pack-screen identifier.
        if ("moddedmc:screen/!display".equals(insertion)) return;
        boolean optional = insertion != null && insertion.startsWith(PackScreen.PREFIX);
        String name = optional ? insertion : title.getString();
        if (!Companion.negotiated() || !name.startsWith(PackScreen.PREFIX) || client.player == null) return;
        if (type != MenuType.GENERIC_9x1 && type != MenuType.GENERIC_9x2 && type != MenuType.GENERIC_9x3
                && type != MenuType.GENERIC_9x4 && type != MenuType.GENERIC_9x5 && type != MenuType.GENERIC_9x6) return;
        var id = Identifier.tryParse(name.substring(PackScreen.PREFIX.length()));
        var inventory = client.player.getInventory();
        var menu = (ChestMenu) type.create(syncId, inventory);
        var layout = id == null ? null : PackScreen.load(client, id);
        if (optional && (layout == null || menu.getRowCount() * 9 != layout.containerSlots())) return;
        client.player.containerMenu = menu;
        ci.cancel();
        if (layout == null || menu.getRowCount() * 9 != layout.containerSlots()) {
            client.player.closeContainer();
            client.player.sendSystemMessage(Component.literal("Missing or invalid moddedMC screen: " + name));
            return;
        }
        client.gui.setScreen(new PackScreen(menu, inventory, id, layout, optional ? title : null));
    }
}
