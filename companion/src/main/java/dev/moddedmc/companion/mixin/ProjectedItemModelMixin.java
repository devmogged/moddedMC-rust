package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ConditionalItemTooltips;
import dev.moddedmc.companion.MeasurementTools;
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
abstract class ProjectedItemModelMixin {
    @Shadow public abstract void appendItemLayers(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed);

    @Inject(method = "appendItemLayers", at = @At("HEAD"), cancellable = true)
    private void moddedmc$projectItemModel(ItemStackRenderState state, ItemStack stack,
            ItemDisplayContext display, Level level, ItemOwner owner, int seed, CallbackInfo ci) {
        ItemStack projected = MeasurementTools.renderStack(stack, owner);
        if (projected == stack) projected = ConditionalItemTooltips.renderLinker(stack);
        if (projected != stack) {
            // Projections no longer match the source ID; the normal resolver bakes the copy.
            appendItemLayers(state, projected, display, level, owner, seed);
            ci.cancel();
        }
    }
}
