package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.DragonDebug;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.rig.MountedCamera;
import net.minecraft.client.MouseHandler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MouseHandler.class)
abstract class DragonDebugScrollMixin {
    @Inject(method="onScroll", at=@At("HEAD"), cancellable=true)
    private void moddedmc$debugScroll(long window, double horizontal, double vertical, CallbackInfo ci) {
        if (DragonDebug.scroll(vertical) || PlayerActions.scrollMounted(vertical) || MountedCamera.scroll(vertical) || PlayerActions.scrollHeldItem(vertical)) ci.cancel();
    }
}
