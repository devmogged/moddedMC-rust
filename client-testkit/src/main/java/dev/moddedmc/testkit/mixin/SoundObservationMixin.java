package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.MovingAudioObservation;
import dev.moddedmc.testkit.Observations;
import java.util.Map;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.sounds.ChannelAccess.ChannelHandle;
import net.minecraft.client.sounds.SoundEngine;
import net.minecraft.client.sounds.SoundEngineExecutor;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(SoundEngine.class)
abstract class SoundObservationMixin {
    @Shadow @Final private Map<SoundInstance, ChannelHandle> instanceToChannel;
    @Shadow @Final private SoundEngineExecutor executor;

    @Inject(method = "play", at = @At("RETURN"))
    private void testkitPlayed(SoundInstance sound, CallbackInfoReturnable<SoundEngine.PlayResult> cir) {
        if (Observations.ENABLED && cir.getReturnValue() == SoundEngine.PlayResult.STARTED) {
            Observations.event("sound", sound.getIdentifier().toString());
            MovingAudioObservation.started(sound, instanceToChannel, executor);
        }
    }

    @Inject(method = "stop(Lnet/minecraft/client/resources/sounds/SoundInstance;)V", at = @At("HEAD"))
    private void testkitStopped(SoundInstance sound, CallbackInfo ci) {
        if (Observations.ENABLED) {
            if (instanceToChannel.containsKey(sound)) Observations.event("sound_stop", sound.getIdentifier().toString());
            MovingAudioObservation.stopped(sound);
        }
    }
}
