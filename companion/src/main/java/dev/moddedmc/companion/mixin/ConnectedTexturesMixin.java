package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BlockEntityPresentation;
import dev.moddedmc.companion.Companion;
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
import net.minecraft.resources.Identifier;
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
    @Unique private ScaffoldingCatalog.Entry moddedmc$scaffold;
    @Unique private BlockEntityPresentation.SignStyle moddedmc$sign;
    @Unique private Set<Identifier> moddedmc$trapdoorTextures = Set.of();
    @Unique private Identifier moddedmc$opaqueSprite;
    @Unique private final int[] moddedmc$tiles = new int[6];

    @Inject(method = "tesselateBlock", at = @At("HEAD"), cancellable = true)
    private void moddedmc$beginBlock(BlockQuadOutput output, float x, float y, float z, BlockAndTintGetter level,
            BlockPos pos, BlockState state, BlockStateModel model, long seed, CallbackInfo callback) {
        if (NativeContainerPresentation.hideBaked(pos, state)) {
            callback.cancel();
            return;
        }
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
