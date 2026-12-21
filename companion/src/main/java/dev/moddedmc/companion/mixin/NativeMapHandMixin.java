package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.NativeMapCanvas;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(FirstPersonHandsAndItemsRenderer.class)
abstract class NativeMapHandMixin {
    @Inject(method = "submitMap", at = @At("HEAD"))
    private void moddedmc$renderMapCanvas(PoseStack pose, SubmitNodeCollector collector, int light,
                                          boolean mainHand, FirstPersonHandsAndItemsRenderState state, CallbackInfo ci) {
        if (mainHand) {
            state.hasMainHandMapData |= NativeMapCanvas.install(state.mainHandItem, state.mainHandMapRenderState, false);
        } else {
            state.hasOffHandMapData |= NativeMapCanvas.install(state.offHandItem, state.offHandMapRenderState, false);
        }
    }
}
