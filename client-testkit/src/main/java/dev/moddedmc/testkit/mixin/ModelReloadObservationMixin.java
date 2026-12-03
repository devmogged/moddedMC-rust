package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.resources.model.ModelManager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import java.util.concurrent.CompletableFuture;

@Mixin(ModelManager.class)
abstract class ModelReloadObservationMixin {
    @Inject(method = "reload", at = @At("HEAD"))
    private void testkitNewModels(CallbackInfoReturnable<CompletableFuture<Void>> cir) {
        if (Observations.ENABLED) Observations.clearBakedModels();
    }
}
