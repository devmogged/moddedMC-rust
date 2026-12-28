package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CameraImpulse;
import dev.moddedmc.companion.LocalFov;
import dev.moddedmc.companion.MusketPresentation;
import dev.moddedmc.companion.ScreenShake;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.rig.RiderSeats;
import dev.moddedmc.companion.rig.DragonCamera;
import dev.moddedmc.companion.rig.MountedCamera;
import dev.moddedmc.companion.rig.MountedView;
import net.minecraft.client.Camera;
import net.minecraft.client.DeltaTracker;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.joml.Vector3fc;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Camera.class)
abstract class CameraImpulseMixin {
    @Shadow protected abstract void move(float forward, float vertical, float lateral);
    @Shadow public abstract float getCameraEntityPartialTicks(DeltaTracker tracker);
    @Shadow public abstract Entity entity();
    @Shadow protected abstract void setPosition(Vec3 position);
    @Shadow public abstract Vec3 position();
    @Shadow protected abstract void setRotation(float yaw, float pitch);
    @Shadow public abstract boolean isDetached();
    @Shadow private float getMaxZoom(float distance) {
        throw new AssertionError();
    }
    @Shadow public abstract float yRot();
    @Shadow public abstract float xRot();
    @Shadow @Final private Quaternionf rotation;
    @Shadow @Final private Vector3f up;
    @Shadow @Final private Vector3f left;
    @Shadow @Final private static Vector3fc UP;
    @Shadow @Final private static Vector3fc LEFT;
    @Shadow private int matrixPropertiesDirty;
    @Unique private final DragonCamera moddedmc$dragonCamera = new DragonCamera();
    @Unique private DragonCamera.Frame moddedmc$cameraFrame = DragonCamera.Frame.NONE;

    // Set the animated eye pivot before vanilla performs third-person collision clipping.
    @Inject(method = "alignWithEntity", at = @At(value = "FIELD",
            target = "Lnet/minecraft/client/Camera;detached:Z", opcode = Opcodes.PUTFIELD,
            shift = At.Shift.AFTER))
    private void moddedmc$seatPivot(float partial, CallbackInfo ci) {
        Entity rider = entity();
        if (rider != null) RiderSeats.prepare(rider.getVehicle(), rider, partial);
        moddedmc$cameraFrame = moddedmc$dragonCamera.update(rider, partial, isDetached());
        if (rider == null) return;
        Vec3 seat = RiderSeats.eyePosition(rider.getVehicle(), rider, partial);
        if (seat != null) setPosition(seat);
        Vec3 pivot = MountedCamera.pivot(rider, position(), partial, isDetached());
        if (!pivot.equals(position())) setPosition(pivot);
    }

    @ModifyArg(method = "alignWithEntity", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/Camera;getMaxZoom(F)F"), index = 0)
    private float moddedmc$dragonZoom(float vanilla) {
        return moddedmc$cameraFrame.zoom() < 0
                ? MountedCamera.distance(entity(), vanilla, isDetached()) : vanilla;
    }

    @Inject(method = "alignWithEntity", at = @At("TAIL"))
    private void moddedmc$dragonOffsets(float partial, CallbackInfo ci) {
        var aim = PlayerActions.aimCamera(entity(), partial);
        if (aim != null) {
            setPosition(aim.position());
            setRotation(aim.yaw(), aim.pitch());
            return;
        }
        var frame = moddedmc$cameraFrame;
        if (isDetached() && frame.zoom() > 0) {
            move(-getMaxZoom(frame.zoom()), 0, 0);
        }
        float recoil = entity() instanceof net.minecraft.world.entity.LivingEntity living
                ? MusketPresentation.recoil(living, partial) : 0;
        if (frame.forward() != 0 || frame.height() != 0 || frame.lateral() != 0)
            move(frame.forward(), frame.height(), frame.lateral());
        if (frame.pitch() != 0 || frame.wobbleYaw() != 0 || frame.wobblePitch() != 0 || recoil != 0) {
            setRotation(yRot() + frame.wobbleYaw(), Math.clamp(xRot() + frame.pitch() + frame.wobblePitch() + recoil, -90, 90));
        }
        var mountedView = MountedView.sample(entity(), partial);
        if (mountedView != null) {
            setPosition(mountedView.position());
            setRotation(mountedView.yaw(), mountedView.pitch());
            return;
        }
        if (frame.wobbleRoll() != 0) {
            rotation.rotateZ((float) Math.toRadians(frame.wobbleRoll()));
            UP.rotate(rotation, up);
            LEFT.rotate(rotation, left);
            matrixPropertiesDirty |= 3;
        }
    }

    @Inject(method = "update", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/Camera;alignWithEntity(F)V", shift = At.Shift.AFTER))
    private void moddedmc$impulse(DeltaTracker tracker, CallbackInfo ci) {
        float partial = getCameraEntityPartialTicks(tracker);
        var offset = ScreenShake.sample(partial).add(CameraImpulse.sample(partial));
        if (offset.lengthSqr() > 0) move((float)offset.x, (float)offset.y, (float)offset.z);
    }

    @Inject(method = "calculateFov", at = @At("RETURN"), cancellable = true)
    private void moddedmc$localFov(float partial, CallbackInfoReturnable<Float> result) {
        float vanilla = result.getReturnValueF();
        float fov = LocalFov.apply(entity(), isDetached(), vanilla);
        if (fov != vanilla) result.setReturnValue(fov);
    }
}
