package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.LogicalBlockModels;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import net.minecraft.client.resources.model.ModelBaker;
import net.minecraft.client.resources.model.ModelBakery;
import net.minecraft.client.resources.model.sprite.MaterialBaker;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Coerce;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import org.spongepowered.asm.mixin.injection.callback.LocalCapture;

@Mixin(ModelBakery.class)
abstract class LogicalBlockModelsBakeryMixin {
    // 26.3 stores a private ModelBakerImpl in slot 5. An exact ModelBaker lookup cannot find it.
    @Inject(method = "bakeModels", at = @At("RETURN"), cancellable = true, locals = LocalCapture.CAPTURE_FAILHARD)
    private void moddedmc$bakeLogicalModels(
            MaterialBaker materialBaker,
            Executor executor,
            CallbackInfoReturnable<CompletableFuture<ModelBakery.BakingResult>> cir,
            @Coerce Object interner,
            @Coerce Object missingModels,
            @Coerce ModelBaker baker) {
        var extra = LogicalBlockModels.bakePending(baker, executor);
        cir.setReturnValue(cir.getReturnValue().thenCombine(extra, (result, baked) -> {
            LogicalBlockModels.stage(baked);
            return result;
        }));
    }
}
