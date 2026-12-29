package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import net.minecraft.world.level.LevelReader;
import net.minecraft.world.level.block.sounds.BlockSoundSet;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(BlockBehaviour.BlockStateBase.class)
abstract class BlockSoundProfileMixin {
    @Inject(method = "getSounds(Lnet/minecraft/world/level/LevelReader;)Lnet/minecraft/world/level/block/sounds/BlockSoundSet;", at = @At("HEAD"), cancellable = true)
    private void moddedmc$soundProfile(LevelReader level, CallbackInfoReturnable<BlockSoundSet> result) {
        var sound = Companion.blockSound((BlockState)(Object)this);
        if (sound != null) result.setReturnValue(sound);
    }
}
