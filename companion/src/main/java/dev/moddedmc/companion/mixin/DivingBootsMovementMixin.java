package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.DivingBoots;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Pose;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LivingEntity.class)
abstract class DivingBootsMovementMixin {
    @Shadow protected boolean jumping;
    @Shadow public float xxa;
    @Shadow public float zza;
    @Unique private boolean moddedmc$wornLavaFloor;

    @Inject(method = "tick", at = @At("HEAD"))
    private void moddedmc$predictHeavyBoots(CallbackInfo ci) {
        if (!((Object) this instanceof LocalPlayer player) || DivingBoots.tier(player) == 0
                || !player.isInWater() || player.getPose() == Pose.SWIMMING || player.getAbilities().flying) return;
        var velocity = player.getDeltaMovement();
        player.setOnGround(player.onGround() || player.verticalCollision);
        if (jumping && player.onGround()) {
            velocity = velocity.add(0.0, 0.5, 0.0);
            player.setOnGround(false);
        } else {
            velocity = velocity.add(0.0, -0.05f, 0.0);
        }
        if (Math.sqrt(velocity.x * velocity.x + velocity.z * velocity.z) < 0.145f
                && (zza > 0.0f || xxa != 0.0f) && !player.isShiftKeyDown()) {
            velocity = velocity.multiply(1.3f, 1.0, 1.3f);
        }
        player.setDeltaMovement(velocity);
    }

    @Inject(method = "travelInLava", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/entity/LivingEntity;move(Lnet/minecraft/world/entity/MoverType;Lnet/minecraft/world/phys/Vec3;)V",
            shift = At.Shift.AFTER))
    private void moddedmc$predictLavaBoots(CallbackInfo ci) {
        if (!((Object) this instanceof LocalPlayer player) || DivingBoots.tier(player) != DivingBoots.NETHERITE) return;
        var velocity = player.getDeltaMovement();
        double vertical = velocity.y < 0.0 ? Math.max(0.0, 2.5 - 2.0 * Math.abs(velocity.y)) : 1.0;
        boolean ground = player.onGround();
        if (!ground) {
            if (jumping && moddedmc$wornLavaFloor) {
                vertical = velocity.y == 0.0 ? 0.0 : (player.isEyeInFluid(FluidTags.LAVA) ? 1.0 : 0.5) / velocity.y;
            } else if (velocity.y > 0.0) {
                vertical = 1.3;
            }
        }
        moddedmc$wornLavaFloor = ground;
        double horizontal = ground && player.isSprinting() ? 1.85 : 1.75;
        player.setDeltaMovement(velocity.multiply(horizontal, vertical, horizontal));
    }
}
