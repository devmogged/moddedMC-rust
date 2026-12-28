package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.HudTextObservation;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(GuiGraphicsExtractor.class)
abstract class HudTextMixin {
    @Inject(method = "text(Lnet/minecraft/client/gui/Font;Lnet/minecraft/network/chat/Component;IIIZ)V",
            at = @At("HEAD"))
    private void testkit$component(Font font, Component text, int x, int y, int color,
                                   boolean shadow, CallbackInfo ci) {
        HudTextObservation.text((GuiGraphicsExtractor)(Object)this, text, x, y);
    }

    @Inject(method = "textWithBackdrop", at = @At("HEAD"))
    private void testkit$withBackdrop(Font font, Component text, int x, int y, int width,
                                     int color, CallbackInfo ci) {
        HudTextObservation.text((GuiGraphicsExtractor)(Object)this, text, x, y);
    }
}
