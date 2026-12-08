package dev.moddedmc.companion;

import net.minecraft.core.BlockPos;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.Level;

public final class SoulCandles {
    static final String ACTION = "quark:soul_candles";
    static boolean enabled;

    private SoulCandles() {}

    public static ParticleOptions particle(Level level, ParticleOptions original, double x, double y, double z) {
        if (!enabled) return original;
        var support = BlockPos.containing(x, y - 1, z);
        var state = level.getBlockState(support);
        if (!state.is(BlockTags.SOUL_FIRE_BASE_BLOCKS) && state.is(BlockTags.ENCHANTMENT_POWER_PROVIDER)) {
            state = level.getBlockState(support.below());
        }
        if (!state.is(BlockTags.SOUL_FIRE_BASE_BLOCKS)) return original;
        if (original == ParticleTypes.SMALL_FLAME) return ParticleTypes.SOUL_FIRE_FLAME;
        if (original == ParticleTypes.SMOKE && Math.random() < 0.1) return ParticleTypes.SOUL;
        return original;
    }
}
