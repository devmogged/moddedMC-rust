package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import java.io.IOException;
import java.util.HashSet;
import java.util.Set;
import java.util.function.IntPredicate;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.level.block.LeavesBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;

/** Optional, wire-state-wide render hints for the server's reserved dry leaf states. */
final class OpaqueLeafCarriers {
    private static final int MAX_STATES = 8192;

    private OpaqueLeafCarriers() {}

    static boolean reservedDryLeaf(BlockState state) {
        // Pack loading can happen before the server's tags are installed.
        // The stock leaf type and its actual state properties are sufficient.
        if (!(state.getBlock() instanceof LeavesBlock)
                || !BuiltInRegistries.BLOCK.getKey(state.getBlock()).getNamespace().equals("minecraft")
                || !state.hasProperty(BlockStateProperties.DISTANCE)
                || !state.hasProperty(BlockStateProperties.WATERLOGGED)) return false;
        return reservedDryLeaf(true, state.getValue(BlockStateProperties.DISTANCE),
                state.getValue(BlockStateProperties.WATERLOGGED));
    }

    static boolean reservedDryLeaf(boolean leaves, int distance, boolean wet) {
        return leaves && distance >= 1 && distance <= 6 && !wet;
    }

    static Set<Integer> parse(JsonElement catalog, IntPredicate eligible) throws IOException {
        if (catalog == null) return Set.of();
        if (!catalog.isJsonArray()) throw new IOException("Expected opaque leaf carrier list");
        var entries = catalog.getAsJsonArray();
        if (entries.size() > MAX_STATES) throw new IOException("Too many opaque leaf carriers");
        var values = new HashSet<Integer>();
        for (var entry : entries) {
            if (!entry.isJsonPrimitive() || !entry.getAsJsonPrimitive().isNumber()) {
                throw new IOException("Invalid opaque leaf carrier");
            }
            final int id;
            try {
                id = entry.getAsBigDecimal().intValueExact();
            } catch (ArithmeticException | NumberFormatException error) {
                throw new IOException("Invalid opaque leaf carrier", error);
            }
            if (id < 0 || id > 65535 || !eligible.test(id) || !values.add(id)) {
                throw new IOException("Invalid or duplicate opaque leaf carrier " + id);
            }
        }
        return Set.copyOf(values);
    }
}
