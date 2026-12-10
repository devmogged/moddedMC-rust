package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

public final class OpaqueConnectedTextures {
    private static final String ENTRY = "assets/moddedmc/moddedmc/opaque-connected-textures.json";
    private static final int MAX_BYTES = 128 * 1024;
    private static final int TILE_COUNT = 8;

    private OpaqueConnectedTextures() {}

    static Map<BlockState, Identifier> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read opaque connected textures", error);
            return Map.of();
        }
    }

    static Map<BlockState, Identifier> load(ZipFile zip) {
        try {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                var bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Connected texture catalog is too large");
                var bindings = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var sprites = new HashMap<BlockState, Identifier>();
                for (var binding : bindings.entrySet()) {
                    int id = Integer.parseInt(binding.getKey());
                    var state = Block.stateById(id);
                    if (id < 0 || Block.getId(state) != id) throw new IOException("Invalid connected texture carrier");
                    sprites.put(state, Identifier.parse(binding.getValue().getAsString()));
                }
                return Map.copyOf(sprites);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read opaque connected textures", error);
            return Map.of();
        }
    }

    public static BakedQuad apply(BakedQuad quad, BlockAndTintGetter level, BlockPos pos, BlockState state,
            Identifier sprite, int[] faceTiles) {
        var source = quad.materialInfo().sprite();
        if (!sprite.equals(source.contents().name())) return quad;
        var target = ConnectedTextures.target(source);
        if (target == null) return quad;

        var face = quad.direction();
        int index = face.get3DDataValue();
        if (faceTiles[index] < 0) {
            faceTiles[index] = ConnectedTextures.omni(pos, face, (neighbor, direction) ->
                    level.getBlockState(neighbor) == state && level.getBlockState(neighbor.relative(face)) != state);
        }
        return ConnectedTextures.retile(quad, target, faceTiles[index], TILE_COUNT);
    }
}
