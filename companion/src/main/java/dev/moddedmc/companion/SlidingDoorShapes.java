package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.function.Function;
import java.util.zip.ZipFile;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.util.Mth;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.DoorBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.slf4j.LoggerFactory;

public record SlidingDoorShapes(Set<BlockState> states, Map<BlockState, VoxelShape> shapes) {
    private static final String ENTRY = "assets/moddedmc/moddedmc/sliding_door_shapes.json";
    private static final int MAX_BYTES = 131_072;
    private static final int MAX_STATES = 1024;
    private static final int MAX_BOXES = 32;

    static final SlidingDoorShapes EMPTY = new SlidingDoorShapes(Set.of(), Map.of());

    static SlidingDoorShapes load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read sliding door shapes", error);
            return EMPTY;
        }
    }

    static SlidingDoorShapes load(ZipFile zip) {
        try {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return EMPTY;
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Sliding door shape catalog is too large");
                var entries = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                if (entries.size() > MAX_STATES) throw new IOException("Too many sliding door shapes");
                var states = new HashSet<BlockState>();
                var shapes = new HashMap<BlockState, VoxelShape>();
                for (var indexed : entries.entrySet()) {
                    int id = Integer.parseInt(indexed.getKey());
                    var state = Block.stateById(id);
                    var boxes = indexed.getValue().getAsJsonArray();
                    if (!(state.getBlock() instanceof DoorBlock) || Block.getId(state) != id
                            || boxes.size() > MAX_BOXES || !states.add(state)) {
                        throw new IOException("Invalid sliding door carrier " + id);
                    }
                    if (boxes.isEmpty()) continue;
                    var shape = Shapes.empty();
                    for (var boxEntry : boxes) {
                        var box = boxEntry.getAsJsonArray();
                        if (box.size() != 6) throw new IOException("Invalid sliding door bounds");
                        var coordinates = new double[6];
                        for (int i = 0; i < coordinates.length; i++) {
                            coordinates[i] = box.get(i).getAsDouble();
                            if (!Double.isFinite(coordinates[i]) || coordinates[i] < -1 || coordinates[i] > 2) {
                                throw new IOException("Invalid sliding door coordinate");
                            }
                        }
                        if (coordinates[0] >= coordinates[3] || coordinates[1] >= coordinates[4]
                                || coordinates[2] >= coordinates[5]) {
                            throw new IOException("Empty sliding door collision box");
                        }
                        shape = Shapes.or(shape, Shapes.box(coordinates[0], coordinates[1], coordinates[2],
                                coordinates[3], coordinates[4], coordinates[5]));
                    }
                    shapes.put(state, shape);
                }
                return new SlidingDoorShapes(Set.copyOf(states), Map.copyOf(shapes));
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read sliding door shapes", error);
            return EMPTY;
        }
    }

    public static void pick(Minecraft client, float partialTick) {
        var player = client.player;
        var level = client.level;
        if (player == null || level == null || client.getCameraEntity() != player
                || !Companion.hasSlidingDoorShapes()) return;

        var origin = player.getEyePosition(partialTick);
        double nearest = client.hitResult == null ? Double.MAX_VALUE
                : client.hitResult.getLocation().distanceToSqr(origin) + 0.5;
        double range = Math.min(nearest, player.blockInteractionRange()) + 1;
        var end = origin.add(player.getViewVector(partialTick).scale(range));
        var hit = clip(pos -> Companion.slidingDoorShape(level.getBlockState(pos), level, pos),
                origin, end, nearest);
        if (hit != null) client.hitResult = hit;
    }

    static BlockHitResult clip(Function<BlockPos, VoxelShape> shapes, Vec3 origin, Vec3 end, double nearest) {
        // The model and collision can cross a block boundary. Vanilla traces only the cells on the ray.
        return BlockGetter.traverseBlocks(origin, end, shapes, (lookup, cell) -> {
            var pos = new BlockPos.MutableBlockPos();
            BlockHitResult closest = null;
            double centerDistance = Double.MAX_VALUE;
            for (int x = -1; x <= 1; x++) {
                for (int y = -1; y <= 1; y++) {
                    for (int z = -1; z <= 1; z++) {
                        pos.setWithOffset(cell, x, y, z);
                        var shape = lookup.apply(pos);
                        if (shape == null) continue;
                        var hit = shape.clip(origin, end, pos);
                        var center = Vec3.atCenterOf(pos);
                        double distance = center.distanceToSqr(origin);
                        if (hit == null || hit.getLocation().distanceToSqr(origin) >= nearest
                                || distance >= centerDistance) continue;

                        var offset = hit.getLocation().subtract(center);
                        var click = center.add(Mth.clamp(offset.x, -1, 1), Mth.clamp(offset.y, -1, 1),
                                Mth.clamp(offset.z, -1, 1));
                        closest = new BlockHitResult(click, hit.getDirection(), pos.immutable(), hit.isInside());
                        centerDistance = distance;
                    }
                }
            }
            return closest;
        }, ignored -> null);
    }
}
