package dev.moddedmc.companion;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Locale;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;
import org.slf4j.LoggerFactory;

/** Client-side distant terrain horizon distance (0..2048 chunks) and detail preset. */
final class DistantTerrainConfig {
    static final int MAX_DISTANCE_CHUNKS = 2048;
    static final int DEFAULT_DISTANCE_CHUNKS = 1024;
    static final int[] DISTANCE_STEPS = {0, 128, 256, 512, 1024, 1536, 2048};
    private static final String FILE = "moddedmc-distant-lod.properties";
    private static final String KEY_DISTANCE = "distance_chunks";
    private static final String KEY_QUALITY = "quality";

    enum Quality {
        ECO(16, "eco", "Eco"),
        BALANCED(8, "balanced", "Balanced"),
        ULTRA(4, "ultra", "Ultra");

        final int minCellBlocks;
        final String key;
        final String label;

        Quality(int minCellBlocks, String key, String label) {
            this.minCellBlocks = minCellBlocks;
            this.key = key;
            this.label = label;
        }

        Quality next() {
            var values = values();
            return values[(ordinal() + 1) % values.length];
        }

        static Quality parse(String value) {
            if (value == null) return BALANCED;
            return switch (value.trim().toLowerCase(Locale.ROOT)) {
                case "eco", "low", "16" -> ECO;
                case "ultra", "high", "4" -> ULTRA;
                default -> BALANCED;
            };
        }
    }

    private int distanceChunks;
    private Quality quality;

    DistantTerrainConfig(int distanceChunks, Quality quality) {
        this.distanceChunks = clampDistance(distanceChunks);
        this.quality = quality == null ? Quality.BALANCED : quality;
    }

    static int clampDistance(int chunks) {
        return Math.max(0, Math.min(MAX_DISTANCE_CHUNKS, chunks));
    }

    int distanceChunks() {
        return distanceChunks;
    }

    Quality quality() {
        return quality;
    }

    int cycleDistance() {
        for (int step : DISTANCE_STEPS) {
            if (step > distanceChunks) {
                distanceChunks = step;
                return distanceChunks;
            }
        }
        distanceChunks = DISTANCE_STEPS[0];
        return distanceChunks;
    }

    Quality cycleQuality() {
        quality = quality.next();
        return quality;
    }

    static DistantTerrainConfig parse(Properties props) {
        int dist = DEFAULT_DISTANCE_CHUNKS;
        String rawDist = props.getProperty(KEY_DISTANCE);
        if (rawDist != null) {
            try {
                dist = clampDistance(Integer.parseInt(rawDist.trim()));
            } catch (NumberFormatException ignored) {}
        }
        return new DistantTerrainConfig(dist, Quality.parse(props.getProperty(KEY_QUALITY)));
    }

    Properties toProperties() {
        var props = new Properties();
        props.setProperty(KEY_DISTANCE, Integer.toString(distanceChunks));
        props.setProperty(KEY_QUALITY, quality.key);
        return props;
    }

    static DistantTerrainConfig load() {
        var props = new Properties();
        Path file = configFile();
        try (var reader = Files.newBufferedReader(file)) {
            props.load(reader);
        } catch (java.nio.file.NoSuchFileException ignored) {
            return new DistantTerrainConfig(DEFAULT_DISTANCE_CHUNKS, Quality.BALANCED);
        } catch (IOException | IllegalArgumentException error) {
            LoggerFactory.getLogger("moddedmc").warn("Cannot read {}", FILE, error);
            return new DistantTerrainConfig(DEFAULT_DISTANCE_CHUNKS, Quality.BALANCED);
        }
        return parse(props);
    }

    void save() {
        Path file = configFile();
        try {
            Files.createDirectories(file.getParent());
            try (var writer = Files.newBufferedWriter(file)) {
                toProperties().store(writer, "moddedMC distant terrain LOD settings (distance_chunks: 0..2048, quality: eco|balanced|ultra)");
            }
        } catch (IOException error) {
            LoggerFactory.getLogger("moddedmc").warn("Cannot save {}", FILE, error);
        }
    }

    private static Path configFile() {
        return FabricLoader.getInstance().getConfigDir().resolve(FILE);
    }
}
