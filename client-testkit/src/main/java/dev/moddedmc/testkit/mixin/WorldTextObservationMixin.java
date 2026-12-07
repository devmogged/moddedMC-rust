package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.testkit.Observations;
import dev.moddedmc.testkit.WorldTextProbe;
import net.minecraft.client.gui.Font;
import net.minecraft.client.renderer.SubmitNodeCollection;
import net.minecraft.util.FormattedCharSequence;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(SubmitNodeCollection.class)
abstract class WorldTextObservationMixin {
    @Inject(method = "submitText", at = @At("HEAD"))
    private void testkitText(PoseStack pose, float x, float y, FormattedCharSequence text,
            boolean shadow, Font.DisplayMode mode, int light, int color, int background,
            int outline, CallbackInfo ci) {
        if (Observations.ENABLED) WorldTextProbe.submitted(text);
    }
}
