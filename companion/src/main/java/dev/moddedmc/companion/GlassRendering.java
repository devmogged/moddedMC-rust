package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

record GlassRendering(Map<BlockState, GlassRendering.Entry> entries, Map<BlockState, GlassRendering.Pillar> pillars) {
    private static final String LAYERS = "assets/moddedmc/moddedmc/glass_render.json";
    private static final String GROUPS = "assets/moddedmc/moddedmc/glass_cull_groups.json";
    private static final String PILLARS = "assets/moddedmc/moddedmc/pillar_glass.json";
    private static final int MAX_BYTES = 1_048_576;
    static final GlassRendering EMPTY = new GlassRendering(Map.of(), Map.of());

    record Entry(ChunkSectionLayer layer, BlockState group) {}
    record Pillar(Direction up, Identifier sprite) {}

    static GlassRendering load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read glass render catalog", error);
            return EMPTY;
        }
    }

    static GlassRendering load(ZipFile zip) {
        try {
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
            var pillars = new HashMap<BlockState, Pillar>();
            for (var indexed : read(zip, PILLARS).entrySet()) {
                var state = stateById(Integer.parseInt(indexed.getKey()));
                if (!states.containsKey(state)) throw new IOException("Missing pillar glass render layer");
                var descriptor = indexed.getValue().getAsJsonArray();
                if (descriptor.size() != 2) throw new IOException("Invalid pillar glass descriptor");
                var up = switch (descriptor.get(0).getAsString()) {
                    case "x" -> Direction.EAST;
                    case "y" -> Direction.UP;
                    case "z" -> Direction.NORTH;
                    default -> throw new IOException("Invalid pillar glass axis");
                };
                pillars.put(state, new Pillar(up, Identifier.parse(descriptor.get(1).getAsString())));
            }
            return new GlassRendering(Map.copyOf(states), Map.copyOf(pillars));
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

    BakedQuad connectPillar(BakedQuad quad, BlockAndTintGetter level, BlockPos pos, BlockState state) {
        var pillar = pillars.get(state);
        if (pillar == null || quad.direction().getAxis() == pillar.up().getAxis()) return quad;
        var source = quad.materialInfo().sprite();
        if (!source.contents().name().equals(pillar.sprite())) return quad;
        var target = ConnectedTextures.target(source);
        if (target == null) return quad;
        // PalettesPillarCTBehaviour flips the down face twice. The up direction stays the same.
        int tile = (level.getBlockState(pos.relative(pillar.up())) == state ? 1 : 0)
                + (level.getBlockState(pos.relative(pillar.up().getOpposite())) == state ? 2 : 0);
        return ConnectedTextures.retile(quad, target, tile, 2);
    }

    Boolean skipRendering(BlockState state, BlockState neighbor) {
        var entry = entries.get(state);
        if (entry == null) return null;
        if (state == neighbor) return true;
        var adjacent = entries.get(neighbor);
        return adjacent != null && entry.group() == adjacent.group();
    }
}
