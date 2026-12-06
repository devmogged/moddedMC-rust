package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.DragonDebug;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.rig.MountedCamera;
import dev.moddedmc.companion.rig.MountedView;
import net.minecraft.client.MouseHandler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MouseHandler.class)
abstract class DragonDebugScrollMixin {
    @Shadow private double accumulatedDX;
    @Shadow private double accumulatedDY;

    @Inject(method = "turnPlayer", at = @At("HEAD"), cancellable = true)
    private void moddedmc$mountedPointer(double elapsed, CallbackInfo ci) {
        if (MountedView.mouse(accumulatedDX, accumulatedDY)) {
            accumulatedDX = accumulatedDY = 0;
            ci.cancel();
        }
    }

    @Inject(method="onScroll", at=@At("HEAD"), cancellable=true)
    private void moddedmc$debugScroll(long window, double horizontal, double vertical, CallbackInfo ci) {
        if (DragonDebug.scroll(vertical) || MountedView.scroll(vertical)
                || MountedCamera.scroll(vertical) || PlayerActions.scrollMounted(vertical)
                || PlayerActions.scrollHeldItem(vertical)) ci.cancel();
    }
}
