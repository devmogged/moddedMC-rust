package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CameraImpulse;
import dev.moddedmc.companion.ScreenShake;
import net.minecraft.client.Camera;
import net.minecraft.client.DeltaTracker;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Camera.class)
abstract class CameraImpulseMixin {
    @Shadow protected abstract void move(float forward, float vertical, float lateral);
    @Shadow public abstract float getCameraEntityPartialTicks(DeltaTracker tracker);

    @Inject(method = "update", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/Camera;alignWithEntity(F)V", shift = At.Shift.AFTER))
    private void moddedmc$impulse(DeltaTracker tracker, CallbackInfo ci) {
        float partial = getCameraEntityPartialTicks(tracker);
        var offset = ScreenShake.sample(partial).add(CameraImpulse.sample(partial));
        if (offset.lengthSqr() > 0) move((float)offset.x, (float)offset.y, (float)offset.z);
    }
}
