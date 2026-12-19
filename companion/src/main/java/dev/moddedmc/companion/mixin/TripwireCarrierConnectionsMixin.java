package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.LogicalBlockShapes;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.LevelReader;
import net.minecraft.world.level.ScheduledTickAccess;
import net.minecraft.world.level.block.TripWireBlock;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Native content uses wire connection bits as a model id, not as links to neighboring blocks. */
@Mixin(TripWireBlock.class)
abstract class TripwireCarrierConnectionsMixin {
    @Inject(method = "updateShape", at = @At("HEAD"), cancellable = true)
    private void moddedmc$retainDeclaredWire(BlockState state, LevelReader world, ScheduledTickAccess ticks,
            BlockPos pos, Direction side, BlockPos neighbor, BlockState neighborState, RandomSource random,
            CallbackInfoReturnable<BlockState> result) {
        if (side.getAxis().isHorizontal() && LogicalBlockShapes.retainTripwire(world, pos, state))
            result.setReturnValue(state);
    }
}
