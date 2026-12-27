package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import com.mojang.blaze3d.vertex.QuadInstance;
import dev.moddedmc.companion.BlockEntityPresentation;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.LogicalBlockModels;
import dev.moddedmc.companion.LogicalBlockShapes;
import dev.moddedmc.companion.NativeContainerPresentation;
import dev.moddedmc.companion.OpaqueConnectedTextures;
import dev.moddedmc.companion.ScaffoldingCatalog;
import dev.moddedmc.companion.ScaffoldingConnectedTextures;
import dev.moddedmc.companion.TrapdoorConnectedTextures;
import java.util.Arrays;
import java.util.Set;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.block.BlockQuadOutput;
import net.minecraft.client.renderer.block.ModelBlockRenderer;
import net.minecraft.client.renderer.block.dispatch.BlockStateModel;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ARGB;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyVariable;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ModelBlockRenderer.class)
abstract class ConnectedTexturesMixin {
    @ModifyExpressionValue(method = "shouldRenderFace", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/level/block/Block;shouldRenderFace(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/core/Direction;)Z"))
    private boolean moddedmc$exposedFloor(boolean visible, BlockAndTintGetter level, BlockState state,
            Direction face, BlockPos neighborPos, @Local(ordinal = 1) BlockState neighbor) {
        return visible || (face == Direction.UP && LogicalBlockShapes.exposesSupport(level, neighborPos, neighbor));
    }

    @Unique private ScaffoldingCatalog.Entry moddedmc$scaffold;
    @Unique private BlockEntityPresentation.SignStyle moddedmc$sign;
    @Unique private Set<Identifier> moddedmc$trapdoorTextures = Set.of();
    @Unique private Identifier moddedmc$opaqueSprite;
    @Unique private int moddedmc$barrelTint = -1;
    @Unique private final int[] moddedmc$tiles = new int[6];

    @ModifyVariable(method = "tesselateBlock", at = @At("HEAD"), argsOnly = true)
    private BlockStateModel moddedmc$barrelModel(BlockStateModel model,
            BlockQuadOutput output, float x, float y, float z, BlockAndTintGetter level,
            BlockPos pos, BlockState state) {
        var logical = LogicalBlockModels.model(level, pos, state);
        if (logical != null) return logical;
        return NativeContainerPresentation.barrelModel(pos, state, model);
    }

    @WrapOperation(method = "putQuadWithTint", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/renderer/block/BlockQuadOutput;put(FFFLnet/minecraft/client/resources/model/geometry/BakedQuad;Lcom/mojang/blaze3d/vertex/QuadInstance;)V"))
    private void moddedmc$barrelTint(BlockQuadOutput output, float x, float y, float z, BakedQuad quad,
            QuadInstance instance, Operation<Void> original) {
        if (moddedmc$barrelTint != -1) instance.setColor(ARGB.multiply(instance.getColor(), moddedmc$barrelTint));
        original.call(output, x, y, z, quad, instance);
    }

    @Inject(method = "tesselateBlock", at = @At("HEAD"), cancellable = true)
    private void moddedmc$beginBlock(BlockQuadOutput output, float x, float y, float z, BlockAndTintGetter level,
            BlockPos pos, BlockState state, BlockStateModel model, long seed, CallbackInfo callback) {
        if (NativeContainerPresentation.hideBaked(pos, state) || LogicalBlockShapes.hideBaked(level, pos, state)) {
            callback.cancel();
            return;
        }
        moddedmc$barrelTint = NativeContainerPresentation.barrelTint(pos, state);
        moddedmc$scaffold = Companion.scaffold(state);
        moddedmc$sign = state.is(Blocks.SPRUCE_SIGN) || state.is(Blocks.SPRUCE_WALL_SIGN)
                || state.is(Blocks.SPRUCE_HANGING_SIGN) || state.is(Blocks.SPRUCE_WALL_HANGING_SIGN)
                ? BlockEntityPresentation.sign(pos) : null;
        moddedmc$trapdoorTextures = Companion.trapdoorTextures(state);
        moddedmc$opaqueSprite = Companion.opaqueConnectedSprite(state);
        if (moddedmc$scaffold != null || !moddedmc$trapdoorTextures.isEmpty() || moddedmc$opaqueSprite != null) {
            Arrays.fill(moddedmc$tiles, -1);
        }
    }

    @ModifyVariable(method = "putQuadWithTint", at = @At("HEAD"), argsOnly = true)
    private BakedQuad moddedmc$replaceSprite(BakedQuad quad, BlockQuadOutput output, float x, float y, float z,
            BlockAndTintGetter level, BlockState state, BlockPos pos) {
        var lootr = NativeContainerPresentation.terrainSkin(pos, state, quad);
        if (lootr != quad) return lootr;
        if (moddedmc$sign != null) return BlockEntityPresentation.canvasQuad(quad, moddedmc$sign);
        var layer = Companion.glassLayer(state);
        if (layer != null) {
            quad = Companion.connectPillarGlass(quad, level, pos, state);
            var m = quad.materialInfo();
            if (m.layer() == layer) return quad;
            var material = new BakedQuad.MaterialInfo(m.sprite(), layer, m.itemRenderType(),
                    m.itemGlintRenderType(), m.itemGlintSpecialRenderType(), m.tintIndex(),
                    m.shadeDirectionOverride(), m.lightEmission());
            return new BakedQuad(quad.position0(), quad.position1(), quad.position2(), quad.position3(),
                    quad.packedUV0(), quad.packedUV1(), quad.packedUV2(), quad.packedUV3(), quad.direction(), material);
        }
        if (moddedmc$scaffold != null) {
            return ScaffoldingConnectedTextures.apply(quad, level, pos, moddedmc$scaffold, moddedmc$tiles);
        }
        if (moddedmc$opaqueSprite != null) {
            return OpaqueConnectedTextures.apply(quad, level, pos, state, moddedmc$opaqueSprite, moddedmc$tiles);
        }
        return moddedmc$trapdoorTextures.isEmpty() ? quad
                : TrapdoorConnectedTextures.apply(quad, level, pos, state, moddedmc$trapdoorTextures, moddedmc$tiles);
    }
}
