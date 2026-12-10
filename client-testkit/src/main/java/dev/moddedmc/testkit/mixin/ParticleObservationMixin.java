package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.particle.Particle;
import net.minecraft.client.particle.ParticleEngine;
import net.minecraft.client.particle.SingleQuadParticle;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.particles.ItemParticleOption;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.core.registries.BuiltInRegistries;
import java.util.Objects;
import dev.moddedmc.testkit.Observations.CustomParticle;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ParticleEngine.class)
abstract class ParticleObservationMixin {
    @Inject(method = "add(Lnet/minecraft/client/particle/Particle;)V", at = @At("RETURN"))
    private void testkitAdded(Particle particle, CallbackInfo ci) {
        if (Observations.ENABLED && particle instanceof CustomParticle custom) {
            Observations.event("particle", custom.moddedmc$effectId().toString());
            Observations.ambientParticle(custom.moddedmc$target());
        }
    }

    @Inject(method = "createParticle", at = @At("RETURN"))
    private void testkitCreated(ParticleOptions options, double x, double y, double z,
        double dx, double dy, double dz, CallbackInfoReturnable<Particle> cir) {
        if (Observations.ENABLED && cir.getReturnValue() != null) {
            Observations.event("particle", BuiltInRegistries.PARTICLE_TYPE.getKey(options.getType()).toString());
            if (options instanceof ItemParticleOption item) {
                var stack = item.getItem().create();
                var name = stack.get(DataComponents.CUSTOM_NAME);
                var sprite = cir.getReturnValue() instanceof SingleQuadParticle particle
                    ? ((ParticleSpriteAccess) particle).testkitSprite().contents().name().toString()
                    : "";
                Observations.itemParticle(
                    BuiltInRegistries.ITEM.getKey(stack.getItem()).toString(),
                    Objects.toString(stack.get(DataComponents.ITEM_MODEL), ""),
                    stack.getCount(), name == null ? "" : name.getString(), sprite);
            }
        }
    }
}
