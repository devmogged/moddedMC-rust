package dev.moddedmc.testkit.reference.mixin;

import dev.engine_room.flywheel.backend.engine.uniform.FrameUniforms;
import dev.moddedmc.testkit.reference.CreateRenderProbe;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;

@Mixin(value = FrameUniforms.class, remap = false)
abstract class FrameUniformsMixin {
    // Flywheel 1.0.6 writes partialTick, renderTicks, renderSeconds, then
    // real-time seconds. Observe the exact third float sent to the frame UBO.
    @ModifyArg(method = "writeTime", at = @At(value = "INVOKE",
            target = "Ldev/engine_room/flywheel/backend/engine/uniform/FrameUniforms;writeFloat(JF)J", ordinal = 2), index = 1)
    private static float testkit$observeRenderSeconds(float seconds) {
        CreateRenderProbe.recordFrame(seconds);
        return seconds;
    }
}
