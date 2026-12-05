package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.CaptureState;
import dev.moddedmc.testkit.Observations;
import net.minecraft.client.renderer.chunk.SectionRenderDispatcher;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** The vanilla queue predicate alone misses tasks already removed by workers. */
@Mixin(SectionRenderDispatcher.class)
abstract class CompileObservationMixin {
    @Inject(method = "runTask", at = @At("HEAD"))
    private void testkitCompileStarted(CallbackInfo ci) {
        if (Observations.ENABLED) CaptureState.compileStarted();
    }

    @Inject(method = "runTask", at = @At("RETURN"))
    private void testkitCompileFinished(CallbackInfo ci) {
        if (Observations.ENABLED) CaptureState.compileFinished();
    }
}
