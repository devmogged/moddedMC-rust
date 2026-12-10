package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CustomEffectHeartOverlays;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class CustomEffectHeartsMixin {
    @Shadow public abstract int getGuiTicks();

    @Inject(method = "extractHearts", at = @At("TAIL"))
    private void moddedmc$customEffectHearts(GuiGraphicsExtractor graphics, Player player,
            int left, int top, int rowHeight, int regenerationIndex, float maxHealth,
            int health, int previousHealth, int absorption, boolean blink, CallbackInfo callback) {
        CustomEffectHeartOverlays.draw(graphics, player, left, top, rowHeight, regenerationIndex,
                maxHealth, health, absorption, getGuiTicks());
    }
}
