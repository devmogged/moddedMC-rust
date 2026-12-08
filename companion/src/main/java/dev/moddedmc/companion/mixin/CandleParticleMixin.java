package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import dev.moddedmc.companion.SoulCandles;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.AbstractCandleBlock;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(AbstractCandleBlock.class)
abstract class CandleParticleMixin {
    @WrapOperation(method = "addParticlesAndSound", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/Level;addParticle(Lnet/minecraft/core/particles/ParticleOptions;DDDDDD)V"))
    private static void moddedmc$soulFlames(Level level, ParticleOptions particle,
            double x, double y, double z, double dx, double dy, double dz, Operation<Void> add) {
        add.call(level, SoulCandles.particle(level, particle, x, y, z), x, y, z, dx, dy, dz);
    }
}
