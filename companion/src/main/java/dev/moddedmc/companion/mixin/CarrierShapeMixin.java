package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.LogicalBlockShapes;
import dev.moddedmc.companion.NativeContainerPresentation;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.shapes.CollisionContext;
import net.minecraft.world.phys.shapes.EntityCollisionContext;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Logical render and movement geometry can differ from the stock wire state's geometry. */
@Mixin(BlockBehaviour.BlockStateBase.class)
abstract class CarrierShapeMixin {
    // Use ordinary player mining modifiers and input. The server owns damage, drops and completion.
    @Inject(method = "getDestroyProgress", at = @At("HEAD"), cancellable = true)
    private void moddedmc$logicalMining(Player player, BlockGetter level, BlockPos pos,
            CallbackInfoReturnable<Float> result) {
        if (player.level() != level) return;
        var hardness = LogicalBlockShapes.emptyHandMiningHardness(level, pos, (BlockState)(Object)this);
        if (hardness != null) {
            // Empty hand has no block-specific tool speed. Use the player's
            // ordinary live modifiers, the reviewed logical hardness, and
            // the native no-correct-tool denominator. Nonempty hands keep
            // the stock prediction until their actual tag rules can be proved.
            if (player.getMainHandItem().isEmpty()) {
                float speed = player.getDestroySpeed(Blocks.STONE.defaultBlockState());
                result.setReturnValue(LogicalBlockShapes.emptyHandMiningProgress(speed, hardness));
            }
            return;
        }
        var material = LogicalBlockShapes.miningMaterial(level, pos, (BlockState)(Object)this);
        if (material == null) return;
        var donor = material.defaultBlockState();
        if (material == Blocks.STRIPPED_SPRUCE_WOOD && moddedmc$woodUsesPickaxeSpeed(player, donor)) {
            // No stock block has both original tool tags. Sample the *player's* pickaxe speed
            // separately; hardness and harvestability still come from the registered wood body.
            float speed = player.getDestroySpeed(Blocks.STONE.defaultBlockState());
            result.setReturnValue(speed / donor.getDestroySpeed(level, pos)
                    / (player.hasCorrectToolForDrops(donor) ? 30.0F : 100.0F));
        } else if (donor != (BlockState)(Object)this) {
            result.setReturnValue(donor.getDestroyProgress(player, level, pos));
        }
    }

    @Unique
    private static boolean moddedmc$woodUsesPickaxeSpeed(Player player, BlockState donor) {
        var tool = player.getMainHandItem().get(DataComponents.TOOL);
        if (tool == null) return false;
        for (var rule : tool.rules()) {
            if (rule.speed().isEmpty()) continue;
            var tag = rule.blocks().unwrapKey().orElse(null);
            if (BlockTags.MINEABLE_WITH_AXE.equals(tag)) return false;
            if (BlockTags.MINEABLE_WITH_PICKAXE.equals(tag)) {
                float speed = rule.speed().get();
                // Never infer eligibility from the item name or from an unrelated stone-only rule.
                return tool.getMiningSpeed(donor) != speed && tool.getMiningSpeed(Blocks.STONE.defaultBlockState()) == speed;
            }
        }
        return false;
    }

    @Inject(method = "getCollisionShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
            + "Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$contextCollision(BlockGetter level, BlockPos pos, CollisionContext context,
            CallbackInfoReturnable<VoxelShape> result) {
        var state = (BlockState)(Object)this;
        var shape = NativeContainerPresentation.contextualShape(pos, state, context);
        if (shape == null) {
            boolean player = context instanceof EntityCollisionContext entity
                    && entity.getEntity() instanceof Player;
            shape = LogicalBlockShapes.movementCollision(state, level, pos, player);
            if (shape == null) shape = Companion.carrierShape(state);
        }
        if (shape != null) result.setReturnValue(shape);
    }

    @Inject(method = "getVisualShape", at = @At("HEAD"), cancellable = true)
    private void moddedmc$contextVisual(BlockGetter level, BlockPos pos, CollisionContext context,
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
        else if (moddedmc$opaqueLeaf()) result.setReturnValue(Shapes.block());
    }

    @Inject(method = {"isSolidRender", "canOcclude"}, at = @At("HEAD"), cancellable = true)
    private void moddedmc$notSolid(CallbackInfoReturnable<Boolean> result) {
        if (moddedmc$transparent()) result.setReturnValue(false);
        else if (moddedmc$opaqueLeaf()) result.setReturnValue(true);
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
        else if (moddedmc$opaqueLeaf()) result.setReturnValue(false);
    }

    @Inject(method = "getLightDampening", at = @At("HEAD"), cancellable = true)
    private void moddedmc$light(CallbackInfoReturnable<Integer> result) {
        if (moddedmc$transparent()) result.setReturnValue(0);
        else if (moddedmc$opaqueLeaf()) result.setReturnValue(15);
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
    private boolean moddedmc$opaqueLeaf() {
        return Companion.opaqueLeafCarrier((BlockState)(Object)this);
    }

    @Unique
    private boolean moddedmc$transparent() {
        var state = (BlockState)(Object)this;
        return Companion.glassLayer(state) != null || Companion.nonOccludingCarrier(state);
    }
}
