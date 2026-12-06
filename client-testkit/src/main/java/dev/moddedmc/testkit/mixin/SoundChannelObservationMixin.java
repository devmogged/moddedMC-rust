package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.audio.Channel;
import dev.moddedmc.testkit.MovingAudioObservation;
import dev.moddedmc.testkit.Observations;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Channel.class)
abstract class SoundChannelObservationMixin implements MovingAudioObservation.MixerChannel {
    @Shadow @Final private int source;
    @Unique private int testkitPlays;

    @Inject(method = "play", at = @At("RETURN"))
    private void testkitPlayed(CallbackInfo ci) {
        if (Observations.ENABLED) testkitPlays++;
    }

    @Override public int testkitSource() { return source; }
    @Override public int testkitPlays() { return testkitPlays; }
}
