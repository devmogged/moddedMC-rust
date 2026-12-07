package dev.moddedmc.companion;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.util.ArrayDeque;
import java.util.HashSet;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientChunkEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.level.chunk.status.ChunkStatus;
import net.minecraft.world.level.levelgen.Heightmap;

/** Local terrain received by the client, partitioned into independently saved regions. */
final class ExploredTerrain {
    private static final int SIDE = 256, CELLS = SIDE * SIDE, MAGIC = 0x4d4d5401;
    private static final int LIMIT = 24, BUDGET = 4, QUEUE_LIMIT = 4096;
    private static final ArrayDeque<ChunkPos> pending = new ArrayDeque<>();
    private static final HashSet<ChunkPos> queued = new HashSet<>();
    private static ClientLevel level;
    private static Store store;
    private static int ticks;

    record RegionKey(int x, int z) {
        static RegionKey at(int x, int z) {
            return new RegionKey(Math.floorDiv(x, SIDE), Math.floorDiv(z, SIDE));
        }
        String fileName() { return "r." + x + "." + z + ".bin"; }
    }

    record Sample(int color, int y) {}

    private static int index(int x, int z) {
        return Math.floorMod(z, SIDE) * SIDE + Math.floorMod(x, SIDE);
    }

    static final class Region {
        final int[] colors = new int[CELLS];
        final int[] heights = new int[CELLS];
        boolean dirty;

        void put(int x, int z, Sample sample) {
            int i = index(x, z);
            if (colors[i] != sample.color || heights[i] != sample.y) {
                colors[i] = sample.color;
                heights[i] = sample.y;
                dirty = true;
            }
        }

        Sample get(int x, int z) {
            int i = index(x, z);
            return colors[i] == 0 ? null : new Sample(colors[i], heights[i]);
        }

        int overview() {
            for (int color : colors) if (color != 0) return color;
            return 0;
        }

        static Region load(Path file) throws IOException {
            Region region = new Region();
            if (!Files.exists(file)) return region;
            if (Files.size(file) != 4L + 8L * CELLS) throw new IOException("Invalid terrain region length");
            try (var input = new DataInputStream(new java.io.BufferedInputStream(Files.newInputStream(file)))) {
                if (input.readInt() != MAGIC) throw new IOException("Invalid terrain region version");
                for (int i = 0; i < CELLS; i++) {
                    region.colors[i] = input.readInt();
                    region.heights[i] = input.readInt();
                }
            }
            return region;
        }

        void save(Path file) throws IOException {
            if (!dirty) return;
            Files.createDirectories(file.getParent());
            Path temp = Files.createTempFile(file.getParent(), "region-", ".tmp");
            try {
                try (var output = new DataOutputStream(new java.io.BufferedOutputStream(Files.newOutputStream(temp)))) {
                    output.writeInt(MAGIC);
                    for (int i = 0; i < CELLS; i++) {
                        output.writeInt(colors[i]);
                        output.writeInt(heights[i]);
                    }
                }
                try {
                    Files.move(temp, file, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
                } catch (java.nio.file.AtomicMoveNotSupportedException ignored) {
                    Files.move(temp, file, StandardCopyOption.REPLACE_EXISTING);
                }
                dirty = false;
            } finally {
                Files.deleteIfExists(temp);
            }
        }
    }

    static final class Store {
        final Path directory;
        final HashSet<RegionKey> known = new HashSet<>();
        final LinkedHashMap<RegionKey, Region> regions = new LinkedHashMap<>(32, 0.75f, true);
        final java.util.HashMap<RegionKey, Integer> overview = new java.util.HashMap<>();

        Store(Path directory) {
            this.directory = directory;
            if (!Files.isDirectory(directory)) return;
            try (var files = Files.newDirectoryStream(directory, "r.*.*.bin")) {
                for (Path file : files) {
                    var parts = file.getFileName().toString().split("\\.");
                    if (parts.length != 4) continue;
                    try {
                        known.add(new RegionKey(Integer.parseInt(parts[1]), Integer.parseInt(parts[2])));
                    } catch (NumberFormatException ignored) {}
                }
            } catch (IOException ignored) {}
        }

        Region region(RegionKey key, boolean create) {
            Region region = regions.get(key);
            if (region != null) return region;
            if (!create && !known.contains(key)) return null;
            if (regions.size() >= LIMIT) {
                var first = regions.entrySet().iterator().next();
                if (!save(first.getKey(), first.getValue())) return null;
                regions.remove(first.getKey());
            }
            try {
                region = Region.load(directory.resolve(key.fileName()));
            } catch (IOException error) {
                // Do not replace a damaged existing region with an empty one.
                return null;
            }
            known.add(key);
            regions.put(key, region);
            return region;
        }

        boolean save(RegionKey key, Region region) {
            try {
                if (region.dirty) overview.put(key, region.overview());
                region.save(directory.resolve(key.fileName()));
                return true;
            } catch (IOException error) {
                return false;
            }
        }

        void flush() {
            for (var entry : regions.entrySet()) save(entry.getKey(), entry.getValue());
        }

        void put(int x, int z, Sample sample) {
            RegionKey key = RegionKey.at(x, z);
            Region region = region(key, true);
            if (region != null) {
                region.put(x, z, sample);
                if (sample.color != 0) overview.put(key, sample.color);
            }
        }

        Sample get(int x, int z) {
            Region region = region(RegionKey.at(x, z), false);
            return region == null ? null : region.get(x, z);
        }

        int[] colors(int x, int z, int step, int columns, int rows) {
            int[] result = new int[columns * rows];
            for (int row = 0; row < rows; row++) for (int col = 0; col < columns; col++) {
                Sample sample = get(x + col * step + step / 2, z + row * step + step / 2);
                if (sample != null) result[row * columns + col] = sample.color;
            }
            // At very large scales preserve sparse explored regions even when a
            // cell's centre falls outside the visited part of that cell.
            if (step >= SIDE) for (RegionKey key : known) {
                long offsetX = (long) key.x * SIDE + SIDE / 2 - x;
                long offsetZ = (long) key.z * SIDE + SIDE / 2 - z;
                if (offsetX < 0 || offsetZ < 0 || offsetX >= (long) step * columns
                        || offsetZ >= (long) step * rows) continue;
                int i = (int)(offsetZ / step) * columns + (int)(offsetX / step);
                if (result[i] != 0) continue;
                Integer color = overview.get(key);
                if (color == null) {
                    Region region = region(key, false);
                    color = region == null ? 0 : region.overview();
                    overview.put(key, color);
                }
                result[i] = color;
            }
            return result;
        }
    }

    static void register() {
        ClientChunkEvents.CHUNK_LOAD.register((world, chunk) -> {
            if (world == level) enqueue(chunk.getPos());
        });
        ClientChunkEvents.CHUNK_UNLOAD.register((world, chunk) -> {
            if (world == level && store != null && queued.contains(chunk.getPos())) {
                sample(world, chunk);
                queued.remove(chunk.getPos());
                pending.remove(chunk.getPos());
            }
        });
        ClientTickEvents.END_CLIENT_TICK.register(ExploredTerrain::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
    }

    private static void clear() {
        if (store != null) store.flush();
        level = null;
        store = null;
        ticks = 0;
        pending.clear();
        queued.clear();
    }

    private static void enqueue(ChunkPos pos) {
        if (pending.size() < QUEUE_LIMIT && queued.add(pos)) pending.addLast(pos);
    }

    private static void tick(Minecraft client) {
        var server = client.getCurrentServer();
        if (!Companion.negotiated() || client.level == null || client.player == null || server == null) {
            if (level != null) clear();
            return;
        }
        if (level != client.level) {
            clear();
            level = client.level;
            try {
                String key = server.ip + "\n" + client.player.getUUID() + "\n" + level.dimension().identifier();
                String digest = HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256")
                        .digest(key.getBytes(StandardCharsets.UTF_8)));
                store = new Store(client.gameDirectory.toPath().resolve("moddedmc").resolve("exploration").resolve(digest));
            } catch (java.security.NoSuchAlgorithmException error) {
                return;
            }
            ChunkPos center = client.player.chunkPosition();
            int radius = Math.clamp(client.options.getEffectiveRenderDistance(), 2, 32);
            for (int dz = -radius; dz <= radius; dz++) for (int dx = -radius; dx <= radius; dx++) {
                if (level.getChunkSource().getChunk(center.x() + dx, center.z() + dz, ChunkStatus.FULL, false) != null)
                    enqueue(new ChunkPos(center.x() + dx, center.z() + dz));
            }
        }
        if (store == null) return;
        if (++ticks % 20 == 0) enqueue(client.player.chunkPosition());
        for (int i = 0; i < BUDGET && !pending.isEmpty(); i++) {
            ChunkPos pos = pending.removeFirst();
            queued.remove(pos);
            LevelChunk chunk = level.getChunkSource().getChunk(pos.x(), pos.z(), ChunkStatus.FULL, false);
            if (chunk != null) sample(level, chunk);
        }
        if (ticks % 100 == 0) store.flush();
    }

    private static void sample(ClientLevel world, LevelChunk chunk) {
        ChunkPos pos = chunk.getPos();
        var block = new BlockPos.MutableBlockPos();
        for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) {
            int wx = pos.getBlockX(x), wz = pos.getBlockZ(z);
            int y = chunk.getHeight(Heightmap.Types.WORLD_SURFACE, x, z);
            if (y < world.getMinY()) continue;
            int surface = y + 1;
            int color = 0;
            while (y >= world.getMinY()) {
                block.set(wx, y, wz);
                color = chunk.getBlockState(block).getMapColor(world, block).col;
                if (color != 0) break;
                y--;
            }
            if (color != 0) store.put(wx, wz, new Sample(0xff000000 | color, surface));
        }
    }

    static int[] colors(int x, int z, int step, int columns, int rows) {
        return store == null ? new int[columns * rows] : store.colors(x, z, step, columns, rows);
    }

    static Sample at(int x, int z) { return store == null ? null : store.get(x, z); }
    static boolean available() { return store != null; }
}
