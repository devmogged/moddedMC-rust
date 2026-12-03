package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import net.minecraft.client.renderer.block.FluidRenderer;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(FluidRenderer.class)
abstract class GlassFluidOverlayMixin {
    // The only getBlock call in tesselate selects the vanilla fluid overlay.
    @Redirect(method = "tesselate", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/block/state/BlockState;getBlock()Lnet/minecraft/world/level/block/Block;"))
    private Block moddedmc$overlayBlock(BlockState state) {
        return Companion.glassLayer(state) != null ? Blocks.GLASS : state.getBlock();
    }
}
