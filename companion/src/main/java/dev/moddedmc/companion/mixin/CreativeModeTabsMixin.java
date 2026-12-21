package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CreativeCatalog;
import net.minecraft.core.WritableRegistry;
import net.minecraft.world.item.CreativeModeTab;
import net.minecraft.world.item.CreativeModeTabs;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(CreativeModeTabs.class)
abstract class CreativeModeTabsMixin {
    @Inject(method = "bootstrap", at = @At("RETURN"))
    private static void moddedmc$registerServerModsTab(
            WritableRegistry<CreativeModeTab> tabs, CallbackInfo callback) {
        // The built-in registry freezes before the client entrypoint runs.
        CreativeCatalog.register(tabs);
    }
}
