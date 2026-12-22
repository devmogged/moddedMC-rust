package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.CaptureState;
import dev.moddedmc.testkit.HudTextObservation;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(value = Hud.class, priority = 900)
abstract class CaptureHudMixin {
    @Inject(method = "extractRenderState", at = @At("HEAD"), cancellable = true)
    private void testkitHideHud(CallbackInfo ci) {
        HudTextObservation.begin(CaptureState.hideHud);
        if (CaptureState.hideHud) ci.cancel();
    }

    // Publish after normal tail injectors have submitted overlays as well.
    @Inject(method = "extractRenderState", at = @At("TAIL"), order = 1100)
    private void testkit$publishHudText(CallbackInfo ci) {
        HudTextObservation.end();
    }
}
