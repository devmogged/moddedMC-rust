package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Share;
import com.llamalad7.mixinextras.sugar.ref.LocalRef;
import dev.moddedmc.companion.Companion;
import net.minecraft.world.level.block.BeaconBeamBlock;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BeaconBlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(BeaconBlockEntity.class)
abstract class BeaconColorMixin {
    // Enter the vanilla colored-block branch for a registered carrier without changing its state.
    @WrapOperation(method = "tick", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/block/state/BlockState;getBlock()Lnet/minecraft/world/level/block/Block;"))
    private static Block moddedmc$beamBlock(BlockState state, Operation<Block> original,
            @Share("beamColor") LocalRef<Integer> color) {
        color.set(Companion.beaconColor(state));
        return color.get() == null ? original.call(state) : Blocks.BEACON;
    }

    // Only replace the input color: vanilla still owns section heights and ARGB averaging.
    @WrapOperation(method = "tick", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/block/BeaconBeamBlock;getColor()I"))
    private static int moddedmc$beamColor(BeaconBeamBlock block, Operation<Integer> original,
            @Share("beamColor") LocalRef<Integer> color) {
        return color.get() == null ? original.call(block) : color.get();
    }
}
