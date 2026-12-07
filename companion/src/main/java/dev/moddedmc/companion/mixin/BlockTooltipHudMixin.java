package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BlockEntityPresentation;
import dev.moddedmc.companion.BlockTooltips;
import dev.moddedmc.companion.HeldItemHud;
import dev.moddedmc.companion.MeasurementTools;
import dev.moddedmc.companion.MountHint;
import dev.moddedmc.companion.MountChoices;
import dev.moddedmc.companion.PlacementPresentations;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class BlockTooltipHudMixin {
    @Inject(method = "setOverlayMessage", at = @At("HEAD"), cancellable = true)
    private void moddedmc$heldItemOverlay(Component text, boolean animateColor, CallbackInfo ci) {
        if (HeldItemHud.intercept(text) || BlockEntityPresentation.interceptNotice(text)) ci.cancel();
    }

    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$blockTooltip(GuiGraphicsExtractor graphics, DeltaTracker delta, CallbackInfo ci) {
        BlockTooltips.drawHud(graphics);
        MeasurementTools.drawHud(graphics);
        HeldItemHud.draw(graphics);
        MountHint.draw(graphics);
        MountChoices.draw(graphics);
        PlacementPresentations.drawHud(graphics, delta);
        dev.moddedmc.companion.CustomEffects.drawHud(graphics);
    }
}
