package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import dev.moddedmc.companion.LogicalBlockShapes;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.Entity;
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
}
