package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.GlidingIndicator;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class GlidingIndicatorMixin {
    @Inject(method = "extractArmor", at = @At("HEAD"), cancellable = true)
    private static void moddedmc$glidingIndicator(GuiGraphicsExtractor graphics, Player player,
                                               int heartY, int rows, int rowSpacing, int left, CallbackInfo ci) {
        if (GlidingIndicator.draw(graphics, player, heartY, rows, rowSpacing, left)) ci.cancel();
    }
}
