package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.PlayerActions;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(FirstPersonHandsAndItemsRenderer.class)
abstract class MountedSightHandsMixin {
    @Inject(method = "submitHandsWithItems", at = @At("HEAD"), cancellable = true)
    private void moddedmc$clearSight(CallbackInfo ci) {
        if (PlayerActions.hideMountHands()) ci.cancel();
    }
}
