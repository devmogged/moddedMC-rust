package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.DivingBoots;
import net.minecraft.client.player.LocalPlayer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(LocalPlayer.class)
abstract class DivingBootsSwimMixin {
    @Inject(method = "isUnderWater", at = @At("HEAD"), cancellable = true)
    private void moddedmc$disableHeavyBootsSwimStart(CallbackInfoReturnable<Boolean> result) {
        if (DivingBoots.tier((LocalPlayer) (Object) this) != 0) result.setReturnValue(false);
    }
}
