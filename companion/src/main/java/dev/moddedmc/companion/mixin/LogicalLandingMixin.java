package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.LogicalBlockShapes;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

/** Keep vanilla contact, crouch cancellation and horizontal restitution in control. */
@Mixin(Entity.class)
abstract class LogicalLandingMixin {
    @ModifyExpressionValue(method = "restituteMovementAfterCollisions", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/entity/Entity;getBlockBounciness(Lnet/minecraft/world/level/block/Block;)D"))
    private double moddedmc$logicalLanding(double carrier) {
        if (!((Object) this instanceof LocalPlayer player)) return carrier;
        // getOnPos() preserves the actual supporting cell for short collision boxes such as a Seat.
        return LogicalBlockShapes.playerRestitution(player.level(), player.getOnPos(), carrier);
    }

    // The current vanilla method has one final velocity write. Keep its
    // collision, sound/event and horizontal results; only a live explicitly
    // registered logical supporting cell owns the old direct Y reflection.
    @WrapOperation(method = "restituteMovementAfterCollisions(Lnet/minecraft/world/level/block/state/BlockState;ZZLnet/minecraft/world/phys/Vec3;)V",
            at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/entity/Entity;setDeltaMovement(Lnet/minecraft/world/phys/Vec3;)V"))
    private void moddedmc$legacyLanding(Entity entity, Vec3 velocity, Operation<Void> original,
            @Local(index = 7) Vec3 incoming) {
        if (entity instanceof LocalPlayer player && player.verticalCollision && player.verticalCollisionBelow) {
            Double restitution = LogicalBlockShapes.registeredPlayerRestitution(player.level(), player.getOnPos());
            if (restitution != null) {
                double y = LogicalBlockShapes.legacyPlayerLandingY(incoming.y, velocity.y,
                        player.isSuppressingBounce(), restitution);
                velocity = new Vec3(velocity.x, y, velocity.z);
            }
        }
        original.call(entity, velocity);
    }
}
