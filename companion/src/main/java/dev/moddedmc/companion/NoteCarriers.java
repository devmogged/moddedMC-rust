package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.Set;
import java.util.zip.ZipFile;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.NoteBlock;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** The verified server pack identifies which Note Block variants are only rendering carriers. */
final class NoteCarriers {
    private static final String ENTRY = "assets/minecraft/blockstates/note_block.json";
    private static final int MAX_BYTES = 1024 * 1024;

    private NoteCarriers() {}

    static Set<BlockState> load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Set.of();
            try (var input = zip.getInputStream(entry)) {
                var bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Note Block variants are too large");
                var variants = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8))
                        .getAsJsonObject().getAsJsonObject("variants");
                if (variants == null) return Set.of();
                var carriers = new HashSet<BlockState>();
                for (var state : Blocks.NOTE_BLOCK.getStateDefinition().getPossibleStates()) {
                    if (state == Blocks.NOTE_BLOCK.defaultBlockState()) continue;
                    String key = "instrument=" + state.getValue(NoteBlock.INSTRUMENT).getSerializedName()
                            + ",note=" + state.getValue(NoteBlock.NOTE)
                            + ",powered=" + state.getValue(NoteBlock.POWERED);
                    var variant = variants.get(key);
                    if (variant == null || !variant.isJsonObject()) continue;
                    var model = variant.getAsJsonObject().get("model");
                    if (model == null || !model.isJsonPrimitive() || !model.getAsJsonPrimitive().isString()) continue;
                    var id = Identifier.tryParse(model.getAsString());
                    if (id != null && !id.getNamespace().equals("minecraft")) carriers.add(state);
                }
                return Set.copyOf(carriers);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read Note Block carriers", error);
            return Set.of();
        }
    }
}
