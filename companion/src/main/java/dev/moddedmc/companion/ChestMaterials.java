package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.renderer.MultiblockChestResources;
import net.minecraft.client.renderer.Sheets;
import net.minecraft.client.renderer.blockentity.state.ChestRenderState;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.resources.Identifier;
import org.slf4j.LoggerFactory;

public final class ChestMaterials {
    private static final String ENTRY = "assets/moddedmc/moddedmc/chest_materials.json";
    private static final int MAX_BYTES = 524_288;

    private ChestMaterials() {}

    public static final class RenderState extends ChestRenderState {
        public SpriteId variant;
        public int tint = -1;
    }

    static Map<Integer, MultiblockChestResources<SpriteId>> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read chest materials", error);
            return Map.of();
        }
    }

    static Map<Integer, MultiblockChestResources<SpriteId>> load(ZipFile zip) {
        try {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Chest material catalog too large");
                var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var entries = new HashMap<Integer, MultiblockChestResources<SpriteId>>();
                for (var material : root.entrySet()) {
                    int stateId = Integer.parseInt(material.getKey());
                    var variants = material.getValue().getAsJsonArray();
                    if (stateId < 0 || variants.size() != 3) throw new IOException("Invalid chest material");
                    entries.put(stateId, new MultiblockChestResources<>(
                            sprite(variants.get(0).getAsString()), sprite(variants.get(1).getAsString()),
                            sprite(variants.get(2).getAsString())));
                }
                return Map.copyOf(entries);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read chest materials", error);
            return Map.of();
        }
    }

    private static SpriteId sprite(String location) throws IOException {
        var id = Identifier.tryParse(location);
        if (id == null) throw new IOException("Invalid chest sprite");
        return Sheets.CHEST_MAPPER.apply(id);
    }
}
