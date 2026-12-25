package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ActorUsePrediction;
import dev.moddedmc.companion.MobIdentity;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.Interaction;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Interaction.class)
abstract class ActorUsePredictionMixin implements MobIdentity.Holder {
    @Unique private MobIdentity moddedmc$identity;

    @Override public MobIdentity moddedmc$mobIdentity() { return moddedmc$identity; }
    @Override public void moddedmc$setMobIdentity(MobIdentity identity) { moddedmc$identity = identity; }

    @Inject(method = "interact", at = @At("HEAD"), cancellable = true)
    private void moddedmc$predictEmptyHand(Player player, InteractionHand hand, Vec3 hit,
            CallbackInfoReturnable<InteractionResult> result) {
        if (player.level().isClientSide() && !player.getItemInHand(hand).isEmpty()
                && ActorUsePrediction.emptyHandOnly((Interaction)(Object)this)) {
            result.setReturnValue(InteractionResult.PASS);
        }
    }
}
