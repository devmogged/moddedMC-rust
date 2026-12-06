package dev.moddedmc.companion;

import java.util.Set;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.state.BlockState;

public final class TrapdoorConnectedTextures {
    private static final int TILE_COUNT = 8;

    private TrapdoorConnectedTextures() {}

    public static BakedQuad apply(BakedQuad quad, BlockAndTintGetter level, BlockPos pos, BlockState state,
            Set<Identifier> textures, int[] faceTiles) {
        var source = quad.materialInfo().sprite();
        if (!textures.contains(source.contents().name())) return quad;
        var target = ConnectedTextures.target(source);
        if (target == null) return quad;

        Direction face = quad.direction();
        int index = face.get3DDataValue();
        if (faceTiles[index] < 0) {
            // TrapdoorCTBehaviour uses the horizontal offset when testing corners.
            faceTiles[index] = ConnectedTextures.omni(pos, face, (neighbor, direction) ->
                    TrapdoorCatalog.connects(state, level.getBlockState(neighbor), direction));
        }
        return ConnectedTextures.retile(quad, target, faceTiles[index], TILE_COUNT);
    }

}
