package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.CaptureState;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class CaptureHudMixin {
    @Inject(method = "extractRenderState", at = @At("HEAD"), cancellable = true)
    private void testkitHideHud(CallbackInfo ci) {
        if (CaptureState.hideHud) ci.cancel();
    }
}
