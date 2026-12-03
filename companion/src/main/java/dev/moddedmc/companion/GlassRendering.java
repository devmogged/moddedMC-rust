package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

final class GlassRendering {
    private static final String ENTRY = "assets/moddedmc/moddedmc/glass_render.json";
    private static final int MAX_BYTES = 1_048_576;

    static Map<BlockState, ChunkSectionLayer> load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Glass render catalog too large");
                var entries = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var layers = new HashMap<BlockState, ChunkSectionLayer>();
                for (var indexed : entries.entrySet()) {
                    int id = Integer.parseInt(indexed.getKey());
                    var state = Block.stateById(id);
                    int layer = indexed.getValue().getAsBigDecimal().intValueExact();
                    if (id < 0 || Block.getId(state) != id || layer < 0 || layer > 1) {
                        throw new IOException("Invalid glass rendering for state " + id);
                    }
                    layers.put(state, layer == 0 ? ChunkSectionLayer.CUTOUT : ChunkSectionLayer.TRANSLUCENT);
                }
                return Map.copyOf(layers);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read glass render catalog", error);
            return Map.of();
        }
    }

    static Boolean skipRendering(Map<BlockState, ChunkSectionLayer> layers, BlockState state, BlockState neighbor) {
        return layers.containsKey(state) ? state == neighbor : null;
    }
}
