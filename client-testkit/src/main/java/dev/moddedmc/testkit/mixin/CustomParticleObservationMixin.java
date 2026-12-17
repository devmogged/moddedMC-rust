package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations.CustomParticle;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.Shadow;

@Pseudo
@Mixin(targets = "dev.moddedmc.companion.CustomParticles$Animated", remap = false)
abstract class CustomParticleObservationMixin implements CustomParticle {
    @Shadow public abstract Identifier effectId();

    @Override public Identifier moddedmc$effectId() {
        return effectId();
    }
}
