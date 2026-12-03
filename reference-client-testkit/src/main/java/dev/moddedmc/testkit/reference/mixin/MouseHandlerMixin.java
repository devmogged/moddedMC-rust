package dev.moddedmc.testkit.reference.mixin;

import dev.moddedmc.testkit.reference.ReferenceTestkit;
import net.minecraft.client.MouseHandler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MouseHandler.class)
abstract class MouseHandlerMixin {
    // Harness input is injected into Minecraft, not the real desktop cursor.
    @Inject(method = "grabMouse", at = @At("HEAD"), cancellable = true)
    private void referenceNoDesktopGrab(CallbackInfo ci) {
        if (ReferenceTestkit.enabled()) {
            ci.cancel();
        }
    }
}
