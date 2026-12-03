package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.gui.components.toasts.ToastManager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ToastManager.class)
abstract class ToastSuppressionMixin {
    @Inject(method = "addToast", at = @At("HEAD"), cancellable = true)
    private void testkitSuppressToast(CallbackInfo ci) {
        if (Observations.ENABLED) ci.cancel();
    }
}
