package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.zip.ZipFile;
import net.minecraft.client.Minecraft;
import net.minecraft.client.color.block.BlockTintSource;
import net.minecraft.client.renderer.BiomeColors;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** Immutable per-carrier model tint declarations from the verified server pack. */
final class ModelTints {
    private static final String ENTRY = "assets/moddedmc/moddedmc/model_tints.json";
    private static final String ITEM_ENTRY = "assets/moddedmc/moddedmc/item_model_tints.json";
    private static final int MAX_BYTES = 1_048_576;
    private static final BlockTintSource WHITE = state -> 0xffffffff;

    record Tint(int kind, int rgb, int itemRgb, PositionNoise positionNoise) implements BlockTintSource {
        @Override
        public int color(BlockState state) {
            return 0xff000000 | (kind == 0 ? rgb : itemRgb);
        }

        @Override
        public int colorInWorld(BlockState state, BlockAndTintGetter level, BlockPos pos) {
            if (kind == 4 && pos != null) return 0xff000000 | positionNoise.color(pos);
            if (level == null || pos == null) return color(state);
            return 0xff000000 | switch (kind) {
                case 1 -> BiomeColors.getAverageGrassColor(level, pos);
                case 2 -> BiomeColors.getAverageFoliageColor(level, pos);
                case 3 -> BiomeColors.getAverageWaterColor(level, pos);
                case 4 -> positionNoise.color(pos);
                default -> rgb;
            };
        }
    }

    record PositionNoise(List<LegacyTintNoise> octaves, float scale,
                         double inputFactor, double valueFactor, float warp, float phase,
                         double hueScale, double hueOffset, float saturation, float brightness,
                         int itemFallback, int itemRgb) {
        int color(BlockPos pos) {
            if (pos == null) return itemRgb;
            float x = pos.getX() * scale;
            float y = pos.getY() * scale;
            float z = pos.getZ() * scale;
            double xv = x + LegacyTintNoise.sin(z) * warp;
            double zv = z + LegacyTintNoise.cos(x) * warp;
            double yv = y + LegacyTintNoise.sin(y + phase) * warp;
            double value = sampleNoise(xv + yv, zv + yv * 2.0);
            float hue = (float) (value * hueScale + hueOffset);
            return java.awt.Color.HSBtoRGB(hue, saturation, brightness) & 0xffffff;
        }

        private double sampleNoise(double x, double y) {
            double sum = 0.0;
            double factor = inputFactor;
            double amplitude = valueFactor;
            for (int i = 0; i < octaves.size(); i++) {
                var noise = octaves.get(i);
                if (noise != null) sum += noise.sample(x * factor, y * factor) * amplitude;
                factor /= 2.0;
                amplitude *= 2.0f;
            }
            return sum;
        }
    }

    static BlockPos inventoryPosition(BlockPos view, BlockPos player) {
        return view != null ? view : player;
    }

    static int itemColor(PositionNoise noise) {
        var client = Minecraft.getInstance();
        BlockPos hit = client != null && client.hitResult instanceof net.minecraft.world.phys.BlockHitResult blockHit
                && blockHit.getType() == net.minecraft.world.phys.HitResult.Type.BLOCK
                ? blockHit.getBlockPos() : null;
        BlockPos player = client == null || client.player == null ? null : client.player.blockPosition();
        return itemColor(noise, hit, player);
    }

    static int itemColor(PositionNoise noise, BlockPos hit, BlockPos player) {
        return 0xff000000 | noise.color(noise.itemFallback() == 1 ? inventoryPosition(hit, player) : null);
    }

    static Map<Identifier, Map<Integer, Tint>> loadItems(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return loadItems(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read item model tints", error);
            return Map.of();
        }
    }

    static Map<Identifier, Map<Integer, Tint>> loadItems(ZipFile zip) {
        try {
            var entry = zip.getEntry(ITEM_ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Item model tint catalog too large");
                return parseItems(new String(bytes, StandardCharsets.UTF_8));
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read item model tints", error);
            return Map.of();
        }
    }

    static Map<Identifier, Map<Integer, Tint>> parseItems(String json) throws IOException {
        var catalog = new HashMap<Identifier, Map<Integer, Tint>>();
        for (var entry : JsonParser.parseString(json).getAsJsonObject().entrySet()) {
            var id = Identifier.tryParse(entry.getKey());
            if (id == null) throw new IOException("Invalid item model id");
            var tints = new HashMap<Integer, Tint>();
            for (var item : entry.getValue().getAsJsonObject().entrySet()) {
                int index = Integer.parseInt(item.getKey());
                var value = item.getValue().getAsJsonObject();
                int kind = value.get("kind").getAsBigDecimal().intValueExact();
                int fallback = value.get("item_rgb").getAsBigDecimal().intValueExact();
                int rgb = value.has("rgb") ? value.get("rgb").getAsBigDecimal().intValueExact() : fallback;
                if (index < 0 || index > 255 || kind < 0 || kind > 4
                        || rgb < 0 || rgb > 0xffffff || fallback < 0 || fallback > 0xffffff)
                    throw new IOException("Invalid item model tint");
                var noise = kind == 4 ? parsePositionNoise(value.getAsJsonObject("position_noise"), fallback) : null;
                tints.put(index, new Tint(kind, rgb, fallback, noise));
            }
            if (!tints.isEmpty()) catalog.put(id, Map.copyOf(tints));
        }
        return Map.copyOf(catalog);
    }

    static Map<BlockState, List<BlockTintSource>> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read model tints", error);
            return Map.of();
        }
    }

    static Map<BlockState, List<BlockTintSource>> load(ZipFile zip) {
        try {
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
                PositionNoise positionNoise = kind == 4 ? parsePositionNoise(value.getAsJsonObject("position_noise"), fallback) : null;
                if (index < 0 || index > 255 || kind < 0 || kind > 4 || rgb < 0 || rgb > 0xffffff
                        || fallback < 0 || fallback > 0xffffff) throw new IOException("Invalid model tint");
                while (sources.size() <= index) sources.add(WHITE);
                sources.set(index, new Tint(kind, rgb, fallback, positionNoise));
            }
            if (!sources.isEmpty()) catalog.put(state, List.copyOf(sources));
        }
        return Map.copyOf(catalog);
    }

    private static PositionNoise parsePositionNoise(com.google.gson.JsonObject value, int fallbackRgb) throws IOException {
        if (value == null) throw new IOException("Missing position noise definition");
        long seed = value.get("seed").getAsBigDecimal().longValueExact();
        var octaveJson = value.getAsJsonArray("octaves");
        if (octaveJson == null || octaveJson.isEmpty() || octaveJson.size() > 16) throw new IOException("Invalid noise octaves");
        var octaveLevels = new ArrayList<Integer>();
        int previous = -13;
        for (var element : octaveJson) {
            int octave = element.getAsBigDecimal().intValueExact();
            if (octave < -12 || octave > 12 || octave <= previous) throw new IOException("Invalid noise octave");
            octaveLevels.add(octave);
            previous = octave;
        }
        double scale = finite(value, "position_scale");
        double warp = finite(value, "domain_warp");
        double phase = finite(value, "vertical_phase");
        double hueScale = finite(value, "hue_scale");
        double hueOffset = finite(value, "hue_offset");
        double saturation = finite(value, "saturation");
        double brightness = finite(value, "brightness");
        int itemFallback = value.get("item_fallback").getAsBigDecimal().intValueExact();
        if (scale <= 0 || scale > 4 || Math.abs(warp) > 16 || Math.abs(phase) > 100
                || Math.abs(hueScale) > 4 || Math.abs(hueOffset) > 4 || saturation < 0 || saturation > 1
                || brightness < 0 || brightness > 1 || (itemFallback != 0 && itemFallback != 1)) {
            throw new IOException("Invalid position noise parameters");
        }
        var random = new Random(seed);
        var noiseLevels = buildOctaves(random, octaveLevels);
        int highest = octaveLevels.get(octaveLevels.size() - 1);
        int total = highest - octaveLevels.get(0) + 1;
        return new PositionNoise(noiseLevels, (float) scale,
                Math.scalb(1.0, highest), 1.0 / (Math.scalb(1.0, total) - 1.0), (float) warp, (float) phase,
                hueScale, hueOffset, (float) saturation, (float) brightness, itemFallback, fallbackRgb);
    }

    private static List<LegacyTintNoise> buildOctaves(Random random, List<Integer> requested) {
        int lowest = requested.get(0);
        int highest = requested.get(requested.size() - 1);
        int count = highest - lowest + 1;
        var levels = new ArrayList<LegacyTintNoise>(java.util.Collections.nCopies(count, null));
        int zeroIndex = highest;
        var zero = new LegacyTintNoise(random);
        if (highest >= 0 && highest < count && requested.contains(0)) levels.set(highest, zero);
        for (int i = zeroIndex + 1; i < count; i++) {
            if (i >= 0 && requested.contains(zeroIndex - i)) levels.set(i, new LegacyTintNoise(random));
            else consumeNoise(random, 262);
        }
        if (highest > 0) {
            long seed = (long) (zero.originSample() * 9.223372036854776E18);
            var highFrequencyRandom = new Random(seed);
            for (int i = zeroIndex - 1; i >= 0; i--) {
                if (i < count && requested.contains(zeroIndex - i)) levels.set(i, new LegacyTintNoise(highFrequencyRandom));
                else consumeNoise(highFrequencyRandom, 262);
            }
        }
        return java.util.Collections.unmodifiableList(levels);
    }

    private static void consumeNoise(Random random, int count) {
        for (int i = 0; i < count; i++) random.nextInt();
    }

    private static double finite(com.google.gson.JsonObject object, String key) throws IOException {
        double value = object.get(key).getAsDouble();
        if (!Double.isFinite(value)) throw new IOException("Invalid position noise " + key);
        return value;
    }
}
