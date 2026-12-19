package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.LogicalBlockShapes;
import dev.moddedmc.companion.NativeContainerPresentation;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.shapes.CollisionContext;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** A partial block on a full-cube carrier must not cull, shade or block like that cube. */
@Mixin(BlockBehaviour.BlockStateBase.class)
abstract class CarrierShapeMixin {
    // Only change the stock client's normal hold duration for a matching logical chest.
    // The server still independently validates mining, and no packet is synthesized here.
    @Inject(method = "getDestroyProgress", at = @At("HEAD"), cancellable = true)
    private void moddedmc$logicalChestMining(Player player, BlockGetter level, BlockPos pos,
            CallbackInfoReturnable<Float> result) {
        if (player.level() == level && LogicalBlockShapes.minesAsChest(level, pos, (BlockState)(Object)this)) {
            result.setReturnValue(Blocks.CHEST.defaultBlockState().getDestroyProgress(player, level, pos));
        }
    }

    @Inject(method = {"getCollisionShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
            + "Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            "getVisualShape"},
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$contextShape(BlockGetter level, BlockPos pos, CollisionContext context,
            CallbackInfoReturnable<VoxelShape> result) {
        var shape = NativeContainerPresentation.contextualShape(pos, (BlockState)(Object)this, context);
        if (shape == null) shape = moddedmc$logicalOrCarrier(level, pos, true);
        if (shape != null) result.setReturnValue(shape);
    }

    @Inject(method = "getShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
            + "Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$contextOutline(BlockGetter level, BlockPos pos, CollisionContext context,
            CallbackInfoReturnable<VoxelShape> result) {
        var shape = NativeContainerPresentation.contextualShape(pos, (BlockState)(Object)this, context);
        if (shape == null) shape = moddedmc$logicalOrCarrier(level, pos, false);
        if (shape != null) result.setReturnValue(shape);
    }

    @Inject(method = {
            "getCollisionShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)"
                    + "Lnet/minecraft/world/phys/shapes/VoxelShape;",
            "getBlockSupportShape"},
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$shape(BlockGetter level, BlockPos pos, CallbackInfoReturnable<VoxelShape> result) {
        var shape = moddedmc$logicalOrCarrier(level, pos, true);
        if (shape != null) result.setReturnValue(shape);
    }

    @Inject(method = {
            "getShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)"
                    + "Lnet/minecraft/world/phys/shapes/VoxelShape;",
            "getInteractionShape"},
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$outline(BlockGetter level, BlockPos pos, CallbackInfoReturnable<VoxelShape> result) {
        var shape = moddedmc$logicalOrCarrier(level, pos, false);
        if (shape != null) result.setReturnValue(shape);
    }

    @Unique
    private VoxelShape moddedmc$logicalOrCarrier(BlockGetter level, BlockPos pos, boolean collision) {
        var state = (BlockState)(Object)this;
        var shape = LogicalBlockShapes.lookup(state, level, pos, collision);
        if (shape != null) return shape;
        return collision ? Companion.carrierShape(state) : Companion.carrierOutline(state);
    }

    @Inject(method = {"getFaceOcclusionShape", "getOcclusionShape"}, at = @At("HEAD"), cancellable = true)
    private void moddedmc$occlusion(CallbackInfoReturnable<VoxelShape> result) {
        if (moddedmc$transparent()) result.setReturnValue(Shapes.empty());
    }

    @Inject(method = {"isSolidRender", "canOcclude"}, at = @At("HEAD"), cancellable = true)
    private void moddedmc$notSolid(CallbackInfoReturnable<Boolean> result) {
        if (moddedmc$transparent()) result.setReturnValue(false);
    }

    @Inject(method = "isCollisionShapeFullBlock", at = @At("HEAD"), cancellable = true)
    private void moddedmc$notFullCollision(BlockGetter level, BlockPos pos, CallbackInfoReturnable<Boolean> result) {
        var shape = moddedmc$logicalOrCarrier(level, pos, true);
        if (shape != null) result.setReturnValue(Block.isShapeFullBlock(shape));
    }

    @Inject(method = "hasLargeCollisionShape", at = @At("HEAD"), cancellable = true)
    private void moddedmc$largeCollision(CallbackInfoReturnable<Boolean> result) {
        var state = (BlockState)(Object)this;
        if (NativeContainerPresentation.shulkerMayExtend(state) || Companion.carrierMayHaveLargeCollision(state)) {
            result.setReturnValue(true);
        }
    }

    @Inject(method = "propagatesSkylightDown", at = @At("HEAD"), cancellable = true)
    private void moddedmc$skylight(CallbackInfoReturnable<Boolean> result) {
        if (moddedmc$transparent()) result.setReturnValue(true);
    }

    @Inject(method = "getLightDampening", at = @At("HEAD"), cancellable = true)
    private void moddedmc$light(CallbackInfoReturnable<Integer> result) {
        if (moddedmc$transparent()) result.setReturnValue(0);
    }

    @Inject(method = "getLightEmission", at = @At("RETURN"), cancellable = true)
    private void moddedmc$emission(CallbackInfoReturnable<Integer> result) {
        if (result.getReturnValueI() != 0 && Companion.darkCarrier((BlockState)(Object)this))
            result.setReturnValue(0);
    }

    @Inject(method = "getShadeBrightness", at = @At("HEAD"), cancellable = true)
    private void moddedmc$shade(BlockGetter level, BlockPos pos, CallbackInfoReturnable<Float> result) {
        if (moddedmc$transparent()) result.setReturnValue(1.0F);
    }

    @Inject(method = "skipRendering", at = @At("HEAD"), cancellable = true)
    private void moddedmc$glassFaces(BlockState neighbor, Direction direction, CallbackInfoReturnable<Boolean> result) {
        var skip = Companion.glassSkipRendering((BlockState)(Object)this, neighbor);
        if (skip != null) result.setReturnValue(skip);
    }

    @Unique
    private boolean moddedmc$transparent() {
        var state = (BlockState)(Object)this;
        return Companion.glassLayer(state) != null || Companion.nonOccludingCarrier(state);
    }
}
