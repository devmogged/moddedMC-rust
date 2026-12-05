package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import dev.moddedmc.companion.Companion;
import net.minecraft.core.BlockPos;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.level.block.SoundType;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(LivingEntity.class)
abstract class BlockSoundFallMixin {
    @WrapOperation(method = "playBlockFallSound", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/block/state/BlockState;getSoundType()Lnet/minecraft/world/level/block/SoundType;"))
    private SoundType moddedmc$fallSound(BlockState state, Operation<SoundType> original) {
        var entity = (LivingEntity)(Object)this;
        var pos = BlockPos.containing(entity.getX(), entity.getY() - 0.2, entity.getZ());
        var sound = Companion.blockSound(state, pos);
        return sound == null ? original.call(state) : sound;
    }
}
