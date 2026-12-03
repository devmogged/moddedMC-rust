package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.CaptureState;
import net.minecraft.client.renderer.GameRenderer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(GameRenderer.class)
abstract class CaptureHandMixin {
    @Inject(method = "renderItemInHand", at = @At("HEAD"), cancellable = true)
    private void testkitHideHand(CallbackInfo ci) {
        if (CaptureState.hideHud) ci.cancel();
    }
}
