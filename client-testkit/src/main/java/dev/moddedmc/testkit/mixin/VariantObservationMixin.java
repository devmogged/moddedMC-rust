package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.renderer.block.dispatch.BlockStateModelPart;
import net.minecraft.client.renderer.block.dispatch.Variant;
import net.minecraft.client.resources.model.ModelBaker;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Variant.class)
abstract class VariantObservationMixin {
    @Inject(method = "bake", at = @At("RETURN"))
    private void testkitBaked(ModelBaker baker, CallbackInfoReturnable<BlockStateModelPart> cir) {
        if (Observations.ENABLED && cir.getReturnValue() != baker.missingBlockModelPart())
            Observations.baked(cir.getReturnValue(), ((Variant)(Object)this).modelLocation().toString());
    }
}
