package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

final class BeaconColors {
    private static final String ENTRY = "assets/moddedmc/moddedmc/beacon_colors.json";
    private static final int MAX_BYTES = 1_048_576;

    static Map<BlockState, Integer> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read beacon colors", error);
            return Map.of();
        }
    }

    static Map<BlockState, Integer> load(ZipFile zip) {
        try {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Beacon color catalog too large");
                var entries = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var colors = new HashMap<BlockState, Integer>();
                for (var indexed : entries.entrySet()) {
                    int id = Integer.parseInt(indexed.getKey());
                    var state = Block.stateById(id);
                    int rgb = indexed.getValue().getAsBigDecimal().intValueExact();
                    if (Block.getId(state) != id || rgb < 0 || rgb > 0xffffff) {
                        throw new IOException("Invalid beacon color for state " + id);
                    }
                    colors.put(state, 0xff000000 | rgb);
                }
                return Map.copyOf(colors);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read beacon colors", error);
            return Map.of();
        }
    }
}
