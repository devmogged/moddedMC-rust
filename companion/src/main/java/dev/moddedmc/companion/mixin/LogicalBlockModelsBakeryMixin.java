package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.LogicalBlockModels;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import net.minecraft.client.resources.model.ModelBaker;
import net.minecraft.client.resources.model.ModelBakery;
import net.minecraft.client.resources.model.sprite.MaterialBaker;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ModelBakery.class)
abstract class LogicalBlockModelsBakeryMixin {
    @Inject(method = "bakeModels", at = @At("RETURN"), cancellable = true)
    private void moddedmc$bakeLogicalModels(
            MaterialBaker materialBaker,
            Executor executor,
            CallbackInfoReturnable<CompletableFuture<ModelBakery.BakingResult>> cir,
            @Local ModelBaker baker) {
        var extra = LogicalBlockModels.bakePending(baker, executor);
        cir.setReturnValue(cir.getReturnValue().thenCombine(extra, (result, baked) -> {
            LogicalBlockModels.stage(baked);
            return result;
        }));
    }
}
