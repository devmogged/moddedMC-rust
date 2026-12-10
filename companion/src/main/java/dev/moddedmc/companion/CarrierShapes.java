package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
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
record CarrierShapes(Map<BlockState, VoxelShape> shapes, Map<BlockState, VoxelShape> outlines) {
    private static final String ENTRY = "assets/moddedmc/moddedmc/carrier_shapes.json";
    private static final String EXPLICIT = "assets/moddedmc/moddedmc/carrier_explicit_shapes.json";
    private static final String LIQUIDS = "assets/moddedmc/moddedmc/liquid_carriers.json";
    private static final int MAX_BYTES = 1_048_576;
    private static final int MAX_STATES = 8192;
    private static final int MAX_BOXES = 32;

    static final CarrierShapes EMPTY = new CarrierShapes(Map.of(), Map.of());

    boolean nonOccluding(BlockState state) {
        var collision = shapes.get(state);
        return collision != null && (!outlines.containsKey(state) || !Block.isShapeFullBlock(collision));
    }

    static CarrierShapes load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read carrier shapes", error);
            return EMPTY;
        }
    }

    static CarrierShapes load(ZipFile zip) {
        try {
            var shapes = new HashMap<BlockState, VoxelShape>();
            readShapes(zip, shapes);
            var liquids = readCatalog(zip, LIQUIDS);
            if (liquids != null) {
                var states = liquids.getAsJsonArray();
                if (states.size() > MAX_STATES) throw new IOException("Too many liquid carriers");
                for (var value : states) {
                    int id = value.getAsBigDecimal().intValueExact();
                    var state = Block.stateById(id);
                    if (id < 0 || Block.getId(state) != id || shapes.putIfAbsent(state, Shapes.empty()) != null)
                        throw new IOException("Invalid or duplicate liquid carrier " + id);
                }
            }
            var outlines = new HashMap<BlockState, VoxelShape>();
            readExplicitShapes(zip, shapes, outlines);
            return new CarrierShapes(Map.copyOf(shapes), Map.copyOf(outlines));
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read carrier shapes", error);
            return EMPTY;
        }
    }

    private static void readShapes(ZipFile zip, Map<BlockState, VoxelShape> shapes) throws IOException {
        var catalog = readCatalog(zip, ENTRY);
        if (catalog == null) return;
        var entries = catalog.getAsJsonObject();
        if (entries.size() > MAX_STATES) throw new IOException("Too many carrier shapes");
        for (var indexed : entries.entrySet()) {
            int id = Integer.parseInt(indexed.getKey());
            var state = Block.stateById(id);
            var boxes = indexed.getValue().getAsJsonArray();
            if (Block.getId(state) != id || boxes.isEmpty()) {
                throw new IOException("Invalid carrier " + id);
            }
            shapes.put(state, readShape(boxes));
        }
    }

    private static void readExplicitShapes(ZipFile zip, Map<BlockState, VoxelShape> shapes,
            Map<BlockState, VoxelShape> outlines) throws IOException {
        var catalog = readCatalog(zip, EXPLICIT);
        if (catalog == null) return;
        var entries = catalog.getAsJsonObject();
        if (entries.size() > MAX_STATES) throw new IOException("Too many explicit carrier shapes");
        for (var indexed : entries.entrySet()) {
            int id = Integer.parseInt(indexed.getKey());
            var state = Block.stateById(id);
            if (id < 0 || Block.getId(state) != id) throw new IOException("Invalid carrier " + id);
            var entry = indexed.getValue().getAsJsonObject();
            shapes.put(state, readShape(entry.getAsJsonArray("collision")));
            outlines.put(state, readShape(entry.getAsJsonArray("outline")));
        }
    }

    private static VoxelShape readShape(JsonArray boxes) throws IOException {
        if (boxes == null || boxes.size() > MAX_BOXES) throw new IOException("Invalid carrier boxes");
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
        return shape;
    }

    private static JsonElement readCatalog(ZipFile zip, String name) throws IOException {
        var entry = zip.getEntry(name);
        if (entry == null) return null;
        try (var input = zip.getInputStream(entry)) {
            byte[] bytes = input.readNBytes(MAX_BYTES + 1);
            if (bytes.length > MAX_BYTES) throw new IOException("Carrier shape catalog is too large");
            return JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8));
        }
    }
}
