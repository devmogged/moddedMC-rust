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
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.slf4j.LoggerFactory;

/** Real shapes of partial blocks the server draws on full-cube carrier states. */
record CarrierShapes(Map<BlockState, VoxelShape> shapes) {
    private static final String ENTRY = "assets/moddedmc/moddedmc/carrier_shapes.json";
    private static final int MAX_BYTES = 1_048_576;
    private static final int MAX_STATES = 8192;
    private static final int MAX_BOXES = 32;

    static final CarrierShapes EMPTY = new CarrierShapes(Map.of());

    static CarrierShapes load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return EMPTY;
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Carrier shape catalog is too large");
                var entries = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                if (entries.size() > MAX_STATES) throw new IOException("Too many carrier shapes");
                var shapes = new HashMap<BlockState, VoxelShape>();
                for (var indexed : entries.entrySet()) {
                    int id = Integer.parseInt(indexed.getKey());
                    var state = Block.stateById(id);
                    var boxes = indexed.getValue().getAsJsonArray();
                    if (Block.getId(state) != id || boxes.isEmpty() || boxes.size() > MAX_BOXES) {
                        throw new IOException("Invalid carrier " + id);
                    }
                    var shape = Shapes.empty();
                    for (var boxEntry : boxes) {
                        var box = boxEntry.getAsJsonArray();
                        if (box.size() != 6) throw new IOException("Invalid carrier bounds");
                        var c = new double[6];
                        for (int i = 0; i < 6; i++) {
                            c[i] = box.get(i).getAsDouble();
                            if (!Double.isFinite(c[i]) || c[i] < -1 || c[i] > 2) {
                                throw new IOException("Invalid carrier coordinate");
                            }
                        }
                        if (c[0] >= c[3] || c[1] >= c[4] || c[2] >= c[5]) throw new IOException("Empty carrier box");
                        shape = Shapes.or(shape, Shapes.box(c[0], c[1], c[2], c[3], c[4], c[5]));
                    }
                    shapes.put(state, shape);
                }
                return new CarrierShapes(Map.copyOf(shapes));
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read carrier shapes", error);
            return EMPTY;
        }
    }
}
