package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.Companion;
import net.minecraft.client.renderer.block.FluidRenderer;
import net.minecraft.client.renderer.chunk.RenderSectionRegion;
import net.minecraft.client.renderer.chunk.SectionCompiler;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.block.RenderShape;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(SectionCompiler.class)
abstract class NativeFluidTerrainMixin {
    @WrapOperation(method = "compile", at = @At(value = "INVOKE", target =
            "Lnet/minecraft/world/level/block/state/BlockState;getRenderShape()Lnet/minecraft/world/level/block/RenderShape;"))
    private RenderShape moddedmc$renderNativeFluid(BlockState state, Operation<RenderShape> original,
            @Local(argsOnly = true) RenderSectionRegion level, @Local(ordinal = 2) BlockPos pos,
            @Local FluidRenderer.Output fluids) {
        if (Companion.tessellateNativeFluid(level, pos, state, fluids)) return RenderShape.INVISIBLE;
        return original.call(state);
    }
}
