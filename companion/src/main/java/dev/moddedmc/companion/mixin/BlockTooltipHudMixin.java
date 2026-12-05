package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BlockTooltips;
import dev.moddedmc.companion.MeasurementTools;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class BlockTooltipHudMixin {
    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$blockTooltip(GuiGraphicsExtractor graphics, DeltaTracker delta, CallbackInfo ci) {
        BlockTooltips.drawHud(graphics);
        MeasurementTools.drawHud(graphics);
    }
}
