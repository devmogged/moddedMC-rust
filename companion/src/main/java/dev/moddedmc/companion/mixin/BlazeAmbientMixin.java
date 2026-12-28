package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import dev.moddedmc.companion.MobModels;
import net.minecraft.world.entity.monster.Blaze;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(Blaze.class)
abstract class BlazeAmbientMixin {
    // On 26.3 this client-only branch plays the Blaze burn sound and emits
    // smoke. Keep the movement logic and the superclass tick intact.
    @ModifyExpressionValue(method = "aiStep", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/Level;isClientSide()Z"))
    private boolean moddedmc$carrierEffects(boolean clientSide) {
        return clientSide && !MobModels.replacesAmbientEffects((Blaze) (Object) this);
    }
}
