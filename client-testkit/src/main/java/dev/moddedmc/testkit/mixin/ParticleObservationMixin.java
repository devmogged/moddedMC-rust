package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.particle.Particle;
import net.minecraft.client.particle.ParticleEngine;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.core.registries.BuiltInRegistries;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ParticleEngine.class)
abstract class ParticleObservationMixin {
    @Inject(method = "createParticle", at = @At("RETURN"))
    private void testkitCreated(ParticleOptions options, double x, double y, double z,
        double dx, double dy, double dz, CallbackInfoReturnable<Particle> cir) {
        if (Observations.ENABLED && cir.getReturnValue() != null)
            Observations.event("particle", BuiltInRegistries.PARTICLE_TYPE.getKey(options.getType()).toString());
    }
}
