package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CameraImpulse;
import dev.moddedmc.companion.ScreenShake;
import dev.moddedmc.companion.rig.RiderSeats;
import net.minecraft.client.Camera;
import net.minecraft.client.DeltaTracker;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Camera.class)
abstract class CameraImpulseMixin {
    @Shadow protected abstract void move(float forward, float vertical, float lateral);
    @Shadow public abstract float getCameraEntityPartialTicks(DeltaTracker tracker);
    @Shadow public abstract Entity entity();
    @Shadow protected abstract void setPosition(Vec3 position);

    // Set the animated eye pivot before vanilla performs third-person collision clipping.
    @Inject(method = "alignWithEntity", at = @At(value = "FIELD",
            target = "Lnet/minecraft/client/Camera;detached:Z", opcode = Opcodes.PUTFIELD,
            shift = At.Shift.AFTER))
    private void moddedmc$seatPivot(float partial, CallbackInfo ci) {
        Entity rider = entity();
        if (rider == null) return;
        Vec3 seat = RiderSeats.eyePosition(rider.getVehicle(), rider, partial);
        if (seat != null) setPosition(seat);
    }

    @Inject(method = "update", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/Camera;alignWithEntity(F)V", shift = At.Shift.AFTER))
    private void moddedmc$impulse(DeltaTracker tracker, CallbackInfo ci) {
        float partial = getCameraEntityPartialTicks(tracker);
        var offset = ScreenShake.sample(partial).add(CameraImpulse.sample(partial));
        if (offset.lengthSqr() > 0) move((float)offset.x, (float)offset.y, (float)offset.z);
    }
}
