package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.NativeMapCanvas;
import net.minecraft.client.renderer.entity.ItemFrameRenderer;
import net.minecraft.client.renderer.entity.state.ItemFrameRenderState;
import net.minecraft.world.entity.decoration.ItemFrame;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemFrameRenderer.class)
abstract class NativeMapFrameMixin {
    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/decoration/ItemFrame;Lnet/minecraft/client/renderer/entity/state/ItemFrameRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$frameCanvas(ItemFrame frame, ItemFrameRenderState state, float delta, CallbackInfo ci) {
        if (NativeMapCanvas.install(frame.getItem(), state.mapRenderState, true)) {
            state.mapId = NativeMapCanvas.CANVAS_ID;
        }
    }
}
