package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.color.block.BlockTintSource;
import net.minecraft.client.renderer.BiomeColors;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** Immutable per-carrier model tint declarations from the verified server pack. */
final class ModelTints {
    private static final String ENTRY = "assets/moddedmc/moddedmc/model_tints.json";
    private static final int MAX_BYTES = 1_048_576;
    private static final BlockTintSource WHITE = state -> 0xffffffff;

    record Tint(int kind, int rgb, int itemRgb) implements BlockTintSource {
        @Override
        public int color(BlockState state) {
            return 0xff000000 | (kind == 0 ? rgb : itemRgb);
        }

        @Override
        public int colorInWorld(BlockState state, BlockAndTintGetter level, BlockPos pos) {
            if (level == null || pos == null) return color(state);
            return 0xff000000 | switch (kind) {
                case 1 -> BiomeColors.getAverageGrassColor(level, pos);
                case 2 -> BiomeColors.getAverageFoliageColor(level, pos);
                case 3 -> BiomeColors.getAverageWaterColor(level, pos);
                default -> rgb;
            };
        }
    }

    static Map<BlockState, List<BlockTintSource>> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Model tint catalog too large");
                return parse(new String(bytes, StandardCharsets.UTF_8));
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read model tints", error);
            return Map.of();
        }
    }

    static Map<BlockState, List<BlockTintSource>> parse(String json) throws IOException {
        var catalog = new HashMap<BlockState, List<BlockTintSource>>();
        for (var indexed : JsonParser.parseString(json).getAsJsonObject().entrySet()) {
            int id = Integer.parseInt(indexed.getKey());
            var state = Block.stateById(id);
            if (id < 0 || Block.getId(state) != id) throw new IOException("Invalid carrier " + id);
            var sources = new ArrayList<BlockTintSource>();
            for (var item : indexed.getValue().getAsJsonObject().entrySet()) {
                int index = Integer.parseInt(item.getKey());
                var value = item.getValue().getAsJsonObject();
                int kind = value.get("kind").getAsBigDecimal().intValueExact();
                int rgb = value.get("rgb").getAsBigDecimal().intValueExact();
                int fallback = value.get("item_rgb").getAsBigDecimal().intValueExact();
                if (index < 0 || index > 255 || kind < 0 || kind > 3 || rgb < 0 || rgb > 0xffffff
                        || fallback < 0 || fallback > 0xffffff) throw new IOException("Invalid model tint");
                while (sources.size() <= index) sources.add(WHITE);
                sources.set(index, new Tint(kind, rgb, fallback));
            }
            if (!sources.isEmpty()) catalog.put(state, List.copyOf(sources));
        }
        return Map.copyOf(catalog);
    }
}