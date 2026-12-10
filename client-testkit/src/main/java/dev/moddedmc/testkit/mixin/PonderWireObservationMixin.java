package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.testkit.Observations;
import dev.moddedmc.testkit.PonderWireProbe;
import net.minecraft.client.renderer.SubmitNodeCollector;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Coerce;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Pseudo
@Mixin(targets = "dev.moddedmc.companion.ponder.PonderRenderer", remap = false)
abstract class PonderWireObservationMixin implements PonderWireProbe.Installed {
    @Inject(method = "renderToTexture(Ldev/moddedmc/companion/ponder/PonderRenderer$State;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;)V", at = @At("RETURN"))
    private void testkitPonderWires(@Coerce Object state, PoseStack pose, SubmitNodeCollector collector, CallbackInfo ci) {
        if (Observations.ENABLED) PonderWireProbe.submitted(state);
    }
}
