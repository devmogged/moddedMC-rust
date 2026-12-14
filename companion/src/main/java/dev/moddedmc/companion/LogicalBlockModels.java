package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import com.mojang.math.Quadrant;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import java.util.function.Consumer;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.block.dispatch.BlockStateModel;
import net.minecraft.client.renderer.block.dispatch.SingleVariant;
import net.minecraft.client.renderer.block.dispatch.Variant;
import net.minecraft.client.resources.model.ModelBaker;
import net.minecraft.client.resources.model.ResolvableModel;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/** Baked block models resolved by logical state ID for static overflow carriers. */
public final class LogicalBlockModels {
    static final Identifier RESOURCE = Identifier.fromNamespaceAndPath("moddedmc", "moddedmc/logical_block_models.json");
    private static final Logger LOGGER = LoggerFactory.getLogger("moddedmc-companion");
    private static final int MAX_BYTES = 32 * 1024 * 1024;
    private static final int MAX_MODELS = 200_000;
    private static final int MAX_STATES = 1_000_000;

    record Spec(Identifier model, int x, int y, boolean uvLock) {
        SingleVariant.Unbaked toUnbaked() {
            var state = new Variant.SimpleModelState(
                    quadrant(x), quadrant(y), Quadrant.R0, uvLock);
            return new SingleVariant.Unbaked(new Variant(model, state));
        }
    }

    record Entry(BlockState carrier, int modelIndex) {}

    record Parsed(Spec[] specs, Map<Integer, Integer> rawCarriers, Map<Integer, Integer> modelIndices) {
        static final Parsed EMPTY = new Parsed(new Spec[0], Map.of(), Map.of());
    }

    private record Pending(SingleVariant.Unbaked[] unbaked, Map<Integer, Entry> states, Set<BlockState> carriers) {
        static final Pending EMPTY = new Pending(new SingleVariant.Unbaked[0], Map.of(), Set.of());
    }

    public record Baked(BlockStateModel[] models, Map<Integer, Entry> states, Set<BlockState> carriers) {
        static final Baked EMPTY = new Baked(new BlockStateModel[0], Map.of(), Set.of());
    }

    private static volatile Pending pending = Pending.EMPTY;
    private static volatile Baked staged = Baked.EMPTY;
    private static volatile Baked active = Baked.EMPTY;

    private LogicalBlockModels() {}

    static Quadrant quadrant(int degrees) {
        return switch (Math.floorMod(degrees, 360)) {
            case 0 -> Quadrant.R0;
            case 90 -> Quadrant.R90;
            case 180 -> Quadrant.R180;
            case 270 -> Quadrant.R270;
            default -> throw new IllegalArgumentException("Invalid model rotation " + degrees);
        };
    }

    static Parsed parse(byte[] bytes) throws IOException {
        if (bytes.length > MAX_BYTES) throw new IOException("Logical block model catalog too large");
        var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
        var modelsJson = root.getAsJsonArray("models");
        var statesJson = root.getAsJsonObject("states");
        if (modelsJson == null || statesJson == null
                || modelsJson.size() > MAX_MODELS || statesJson.size() > MAX_STATES) {
            throw new IOException("Invalid logical block model catalog bounds");
        }
        var specs = new Spec[modelsJson.size()];
        for (int i = 0; i < specs.length; i++) {
            var row = modelsJson.get(i).getAsJsonArray();
            if (row.size() != 4) throw new IOException("Invalid logical block model entry");
            var id = Identifier.parse(row.get(0).getAsString());
            int x = row.get(1).getAsBigDecimal().intValueExact();
            int y = row.get(2).getAsBigDecimal().intValueExact();
            if (x % 90 != 0 || y % 90 != 0) throw new IOException("Non-orthogonal model rotation");
            boolean uvLock = row.get(3).getAsBoolean();
            specs[i] = new Spec(id, Math.floorMod(x, 360), Math.floorMod(y, 360), uvLock);
        }
        var rawCarriers = new HashMap<Integer, Integer>(statesJson.size());
        var modelIndices = new HashMap<Integer, Integer>(statesJson.size());
        for (var indexed : statesJson.entrySet()) {
            int stateId = Integer.parseInt(indexed.getKey());
            var pair = indexed.getValue().getAsJsonArray();
            if (pair.size() != 2) throw new IOException("Invalid logical block model state reference");
            int carrierId = pair.get(0).getAsBigDecimal().intValueExact();
            int modelIndex = pair.get(1).getAsBigDecimal().intValueExact();
            if (stateId <= 0 || carrierId < 0 || modelIndex < 0 || modelIndex >= specs.length) {
                throw new IOException("Invalid logical block model state identity");
            }
            rawCarriers.put(stateId, carrierId);
            modelIndices.put(stateId, modelIndex);
        }
        return new Parsed(specs, Map.copyOf(rawCarriers), Map.copyOf(modelIndices));
    }

    public static void prepare(ResourceManager resourceManager) {
        var resource = resourceManager.getResource(RESOURCE);
        if (resource.isEmpty()) {
            pending = Pending.EMPTY;
            return;
        }
        try (var input = resource.get().open()) {
            var bytes = input.readNBytes(MAX_BYTES + 1);
            var parsed = parse(bytes);
            var unbaked = new SingleVariant.Unbaked[parsed.specs.length];
            for (int i = 0; i < parsed.specs.length; i++) {
                unbaked[i] = parsed.specs[i].toUnbaked();
            }
            var states = new HashMap<Integer, Entry>(parsed.modelIndices.size());
            var carriers = new HashSet<BlockState>();
            for (var entry : parsed.modelIndices.entrySet()) {
                int stateId = entry.getKey();
                int carrierId = parsed.rawCarriers.get(stateId);
                var carrier = Block.stateById(carrierId);
                if (Block.getId(carrier) != carrierId) {
                    throw new IOException("Unknown carrier state id " + carrierId);
                }
                carriers.add(carrier);
                states.put(stateId, new Entry(carrier, entry.getValue()));
            }
            pending = new Pending(unbaked, Map.copyOf(states), Set.copyOf(carriers));
        } catch (IOException | RuntimeException error) {
            LOGGER.warn("Could not read logical block models", error);
            pending = Pending.EMPTY;
        }
    }

    public static void addRoots(Consumer<ResolvableModel> addRoot) {
        var current = pending;
        for (var model : current.unbaked) {
            addRoot.accept(model);
        }
    }

    public static CompletableFuture<Baked> bakePending(ModelBaker baker, Executor executor) {
        var current = pending;
        if (current.unbaked.length == 0 || current.states.isEmpty()) {
            return CompletableFuture.completedFuture(Baked.EMPTY);
        }
        return CompletableFuture.supplyAsync(() -> {
            var baked = new BlockStateModel[current.unbaked.length];
            for (int i = 0; i < current.unbaked.length; i++) {
                try {
                    baked[i] = current.unbaked[i].bake(baker);
                } catch (RuntimeException error) {
                    LOGGER.warn("Unable to bake logical block model {}", current.unbaked[i].variant().modelLocation(), error);
                }
            }
            return new Baked(baked, current.states, current.carriers);
        }, executor);
    }

    public static void stage(Baked baked) {
        staged = baked == null ? Baked.EMPTY : baked;
    }

    public static void applyStaged() {
        active = staged;
    }

    static void clear() {
        active = Baked.EMPTY;
    }

    public static BlockStateModel model(BlockAndTintGetter level, BlockPos pos, BlockState carrier) {
        if (!Companion.canUseLogicalBlockModels()) return null;
        var current = active;
        if (current.states.isEmpty() || !current.carriers.contains(carrier)) return null;
        var id = LogicalBlockShapes.stateId(level, pos);
        if (id == null) return null;
        var entry = current.states.get(id);
        if (entry == null || entry.carrier != carrier) return null;
        return current.models[entry.modelIndex];
    }

    static boolean sectionChanged(Map<Integer, Integer> before, Map<Integer, Integer> after) {
        var states = active.states;
        if (states.isEmpty()) return false;
        return changedEntries(before, after, states) || changedEntries(after, before, states);
    }

    static boolean deltaChanged(Map<Integer, Integer> before, Map<Integer, Integer> delta) {
        var states = active.states;
        if (states.isEmpty()) return false;
        for (var entry : delta.entrySet()) {
            int previous = before == null ? 0 : before.getOrDefault(entry.getKey(), 0);
            if (!java.util.Objects.equals(states.get(previous), states.get(entry.getValue()))) {
                return true;
            }
        }
        return false;
    }

    private static boolean changedEntries(Map<Integer, Integer> source, Map<Integer, Integer> other,
                                          Map<Integer, Entry> states) {
        if (source == null) return false;
        for (var entry : source.entrySet()) {
            var model = states.get(entry.getValue());
            if (model != null && (other == null
                    || !model.equals(states.get(other.getOrDefault(entry.getKey(), 0))))) {
                return true;
            }
        }
        return false;
    }
}
