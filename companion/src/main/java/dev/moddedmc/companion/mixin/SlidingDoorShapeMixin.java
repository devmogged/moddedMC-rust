package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.shapes.CollisionContext;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(BlockBehaviour.BlockStateBase.class)
abstract class SlidingDoorShapeMixin {
    @Inject(method = {"getCollisionShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
            + "Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            "getShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
            + "Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;"},
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$contextShape(BlockGetter level, BlockPos pos, CollisionContext context,
            CallbackInfoReturnable<VoxelShape> result) {
        var shape = Companion.slidingDoorShape((BlockState)(Object)this, level, pos);
        if (shape != null) result.setReturnValue(shape);
    }

    @Inject(method = {
            "getCollisionShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)"
                    + "Lnet/minecraft/world/phys/shapes/VoxelShape;", "getInteractionShape"},
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$shape(BlockGetter level, BlockPos pos, CallbackInfoReturnable<VoxelShape> result) {
        var shape = Companion.slidingDoorShape((BlockState)(Object)this, level, pos);
        if (shape != null) result.setReturnValue(shape);
    }

    @Inject(method = "hasLargeCollisionShape", at = @At("HEAD"), cancellable = true)
    private void moddedmc$large(CallbackInfoReturnable<Boolean> result) {
        if (Companion.slidingDoorShape((BlockState)(Object)this) != null) result.setReturnValue(true);
    }
}
