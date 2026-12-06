package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.AutoWalk;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class AutoWalkHudMixin {
    @Inject(method = "extractItemHotbar", at = @At("TAIL"))
    private void moddedmc$autoWalk(GuiGraphicsExtractor graphics, DeltaTracker delta, CallbackInfo ci) {
        AutoWalk.drawHud(graphics);
    }
}
