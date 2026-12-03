package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.sounds.SoundEngine;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(SoundEngine.class)
abstract class SoundObservationMixin {
    @Inject(method = "play", at = @At("RETURN"))
    private void testkitPlayed(SoundInstance sound, CallbackInfoReturnable<SoundEngine.PlayResult> cir) {
        if (Observations.ENABLED && cir.getReturnValue() == SoundEngine.PlayResult.STARTED)
            Observations.event("sound", sound.getIdentifier().toString());
    }
}
