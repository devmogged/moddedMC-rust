package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MusketPresentation;
import net.minecraft.client.multiplayer.MultiPlayerGameMode;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(MultiPlayerGameMode.class)
abstract class ScopeUseMixin {
    @Inject(method = "useItem", at = @At("HEAD"), cancellable = true)
    private void moddedmc$scopeUse(Player player, InteractionHand hand, CallbackInfoReturnable<InteractionResult> cir) {
        if (player instanceof LocalPlayer local && MusketPresentation.suppressUse(local, hand))
            cir.setReturnValue(InteractionResult.FAIL);
    }
}
