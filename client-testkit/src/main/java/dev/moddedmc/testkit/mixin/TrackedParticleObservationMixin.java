package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations.CustomParticle;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.Shadow;

@Pseudo
@Mixin(targets = "dev.moddedmc.companion.CustomParticles$TrackedParticle", remap = false)
abstract class TrackedParticleObservationMixin implements CustomParticle {
    @Shadow public abstract Identifier effectId();
    @Shadow public abstract Entity target();

    @Override public Identifier moddedmc$effectId() { return effectId(); }
    @Override public Entity moddedmc$target() { return target(); }
}
