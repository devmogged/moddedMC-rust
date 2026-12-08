package dev.moddedmc.testkit.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import dev.moddedmc.testkit.Observations;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.SubtitleOverlay;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(SubtitleOverlay.class)
abstract class SubtitleObservationMixin {
    @WrapOperation(method = "extractRenderState", at = @At(value = "INVOKE", target =
            "Lnet/minecraft/client/gui/GuiGraphicsExtractor;text(Lnet/minecraft/client/gui/Font;"
            + "Lnet/minecraft/network/chat/Component;III)V"))
    private void testkitObserveSubtitle(GuiGraphicsExtractor graphics, Font font, Component subtitle,
            int x, int y, int color, Operation<Void> original) {
        original.call(graphics, font, subtitle, x, y, color);
        if (Observations.ENABLED) Observations.event("subtitle", subtitle.getString());
    }
}
