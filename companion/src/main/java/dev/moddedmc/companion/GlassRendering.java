package dev.moddedmc.companion;

import com.google.gson.JsonObject;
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

record GlassRendering(Map<BlockState, GlassRendering.Entry> entries) {
    private static final String LAYERS = "assets/moddedmc/moddedmc/glass_render.json";
    private static final String GROUPS = "assets/moddedmc/moddedmc/glass_cull_groups.json";
    private static final int MAX_BYTES = 1_048_576;
    static final GlassRendering EMPTY = new GlassRendering(Map.of());

    record Entry(ChunkSectionLayer layer, BlockState group) {}

    static GlassRendering load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            var states = new HashMap<BlockState, Entry>();
            for (var indexed : read(zip, LAYERS).entrySet()) {
                var state = stateById(Integer.parseInt(indexed.getKey()));
                int layer = indexed.getValue().getAsBigDecimal().intValueExact();
                if (layer < 0 || layer > 1) {
                    throw new IOException("Invalid glass render layer " + layer);
                }
                states.put(state, new Entry(layer == 0 ? ChunkSectionLayer.CUTOUT : ChunkSectionLayer.TRANSLUCENT,
                        state));
            }
            var groups = new HashMap<BlockState, BlockState>();
            for (var indexed : read(zip, GROUPS).entrySet()) {
                var state = stateById(Integer.parseInt(indexed.getKey()));
                var group = stateById(indexed.getValue().getAsBigDecimal().intValueExact());
                groups.put(state, group);
            }
            for (var indexed : groups.entrySet()) {
                var state = states.get(indexed.getKey());
                var group = states.get(indexed.getValue());
                if (state == null || group == null || state.layer() != group.layer()
                        || groups.containsKey(indexed.getValue())) {
                    throw new IOException("Invalid glass cull group for state " + Block.getId(indexed.getKey()));
                }
                states.put(indexed.getKey(), new Entry(state.layer(), indexed.getValue()));
            }
            return new GlassRendering(Map.copyOf(states));
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read glass render catalog", error);
            return EMPTY;
        }
    }

    private static JsonObject read(ZipFile zip, String path) throws IOException {
        var entry = zip.getEntry(path);
        if (entry == null) return new JsonObject();
        try (var input = zip.getInputStream(entry)) {
            byte[] bytes = input.readNBytes(MAX_BYTES + 1);
            if (bytes.length > MAX_BYTES) throw new IOException("Glass catalog too large: " + path);
            return JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
        }
    }

    private static BlockState stateById(int id) throws IOException {
        var state = Block.stateById(id);
        if (id < 0 || Block.getId(state) != id) throw new IOException("Invalid glass state " + id);
        return state;
    }

    ChunkSectionLayer layer(BlockState state) {
        var entry = entries.get(state);
        return entry == null ? null : entry.layer();
    }

    Boolean skipRendering(BlockState state, BlockState neighbor) {
        var entry = entries.get(state);
        if (entry == null) return null;
        if (state == neighbor) return true;
        var adjacent = entries.get(neighbor);
        return adjacent != null && entry.group() == adjacent.group();
    }
}
