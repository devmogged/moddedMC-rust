package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import net.minecraft.world.level.block.SoundType;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(BlockBehaviour.BlockStateBase.class)
abstract class BlockSoundProfileMixin {
    @Inject(method = "getSoundType", at = @At("HEAD"), cancellable = true)
    private void moddedmc$soundProfile(CallbackInfoReturnable<SoundType> result) {
        var sound = Companion.blockSound((BlockState)(Object)this);
        if (sound != null) result.setReturnValue(sound);
    }
}
