package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.NativeMapCanvas;
import net.minecraft.client.renderer.MapRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.MapRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MapRenderer.class)
abstract class NativeMapRendererMixin {
    @Inject(method = "render", at = @At("TAIL"))
    private void moddedmc$submitCanvasOverlays(MapRenderState state, PoseStack pose, SubmitNodeCollector collector,
                                               boolean frame, int light, CallbackInfo ci) {
        NativeMapCanvas.submit(state, pose, collector, frame, light);
    }
}
