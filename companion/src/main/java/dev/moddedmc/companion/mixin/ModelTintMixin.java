package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import java.util.List;
import net.minecraft.client.color.block.BlockColors;
import net.minecraft.client.color.block.BlockTintSource;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(BlockColors.class)
abstract class ModelTintMixin {
    @Inject(method = "getTintSources", at = @At("HEAD"), cancellable = true)
    private void moddedmc$modelTints(BlockState state, CallbackInfoReturnable<List<BlockTintSource>> result) {
        var sources = Companion.modelTints(state);
        if (sources != null) result.setReturnValue(sources);
    }
}