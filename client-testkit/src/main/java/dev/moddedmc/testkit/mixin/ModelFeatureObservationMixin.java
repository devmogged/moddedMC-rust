package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.EntityPresentationProbe;
import dev.moddedmc.testkit.Observations;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ModelFeatureRenderer.class)
abstract class ModelFeatureObservationMixin {
    @Inject(method = "prepareModel", at = @At("TAIL"))
    private void testkitPrepared(ModelFeatureRenderer.Submit<?> submit, CallbackInfo ci) {
        if (Observations.ENABLED) EntityPresentationProbe.prepared(submit);
    }
}
