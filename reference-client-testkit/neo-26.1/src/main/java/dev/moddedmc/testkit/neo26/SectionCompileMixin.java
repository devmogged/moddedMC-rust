package dev.moddedmc.testkit.neo26;

import dev.moddedmc.testkit.NeoForge26;
import net.minecraft.client.renderer.chunk.SectionRenderDispatcher;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(SectionRenderDispatcher.class)
abstract class SectionCompileMixin {
    @Inject(method = "runTask", at = @At("HEAD"))
    private void startCompile(CallbackInfo ci) {
        NeoForge26.COMPILING.incrementAndGet();
    }

    @Inject(method = "runTask", at = @At("RETURN"))
    private void finishCompile(CallbackInfo ci) {
        NeoForge26.COMPILING.decrementAndGet();
    }
}
