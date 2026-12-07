package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.TinyPotatoArt;
import net.minecraft.client.renderer.item.ItemModelResolver;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.world.entity.ItemOwner;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemModelResolver.class)
abstract class TinyPotatoItemModelMixin {
    @Shadow public abstract void appendItemLayers(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed);

    @Inject(method = "appendItemLayers", at = @At("HEAD"), cancellable = true)
    private void moddedmc$tinyPotatoModel(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed, CallbackInfo ci) {
        ItemStack projected = TinyPotatoArt.renderStack(stack);
        if (projected != stack) {
            appendItemLayers(state, projected, display, level, owner, seed);
            ci.cancel();
        }
    }
}
