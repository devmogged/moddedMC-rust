package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CustomEffects;
import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Player.class)
abstract class CustomEffectFoodMixin {
    @Inject(method = "canEat", at = @At("RETURN"), cancellable = true)
    private void moddedmc$admitFoodWhileEffectActive(boolean alwaysEdible, CallbackInfoReturnable<Boolean> result) {
        if (result.getReturnValueZ()) return;
        var client = Minecraft.getInstance();
        if ((Object) this == client.player && client.level != null
                && CustomEffects.allowsFullHungerFood(client.level.getGameTime())) {
            result.setReturnValue(true);
        }
    }
}
