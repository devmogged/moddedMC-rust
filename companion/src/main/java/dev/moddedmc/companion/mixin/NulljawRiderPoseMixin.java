package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.rig.RiderSeats;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.world.entity.Avatar;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(AvatarRenderer.class)
abstract class NulljawRiderPoseMixin {
    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/Avatar;Lnet/minecraft/client/renderer/entity/state/AvatarRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$nulljawStandingPose(Avatar rider, AvatarRenderState state, float delta, CallbackInfo ci) {
        if (!state.isPassenger) return;
        var rig = RiderSeats.cameraRig(rider.getVehicle(), rider, delta);
        // Saints Dragons' Fabric RiderMixin clears the seated model pose for Nulljaw.
        if (rig != null && rig.species().equals("nulljaw")) state.isPassenger = false;
    }
}
