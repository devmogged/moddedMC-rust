package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.rig.DisplayMeshes;
import dev.moddedmc.companion.rig.DisplayRigs;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.renderer.item.ItemModelResolver;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.world.entity.ItemOwner;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemModelResolver.class)
abstract class RigItemModelMixin {
    @Inject(method = "appendItemLayers", at = @At("HEAD"), cancellable = true)
    private void moddedmc$rigItem(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed, CallbackInfo ci) {
        if (Companion.negotiated() && FabricLoader.getInstance().isModLoaded("geckolib")
                && DisplayRigs.appendItem(state, stack, display)) ci.cancel();
    }

    @Inject(method = "appendItemLayers", at = @At("RETURN"))
    private void moddedmc$meshItem(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed, CallbackInfo ci) {
        DisplayMeshes.decorateItem(state, stack);
    }
}
