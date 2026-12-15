package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.zip.DataFormatException;
import java.util.zip.Inflater;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Streams server-computed hierarchical clipmap LOD tiles up to 2,048 chunks, builds
 * watertight voxel-column meshes off-thread, and hands ready meshes to {@link DistantTerrainRenderer}.
 */
public final class DistantTerrain {
    private static final Logger LOGGER = LoggerFactory.getLogger("moddedmc-companion");
    static final int WIRE_VERSION = 1;
    static final int OP_TILE = 1;
    static final int OP_CLEAR_DIMENSION = 2;
    static final int TILE_SIDE = 32;
    static final int TILE_CELLS = TILE_SIDE * TILE_SIDE;
    static final int MAX_LEVEL = 7;
    static final int MAX_COMPRESSED_BYTES = 64 * 1024;
    static final int MAX_UNCOMPRESSED_BYTES = TILE_CELLS * 12;
    static final int FLAG_WATER = 1;
    static final int FLAG_EMISSIVE = 2;
    static final int FLAG_VOID = 4;
    static final int VERTEX_BYTES = 16; // 3 * float32 (pos) + 4 * uint8 (rgba)
    static final int MAX_RESIDENT_TILES = 512;

    private static volatile DistantTerrainConfig config;
    private static final ExecutorService WORKERS = Executors.newFixedThreadPool(2, runnable -> {
        var thread = new Thread(runnable, "moddedmc-lod-mesh");
        thread.setDaemon(true);
        thread.setPriority(Thread.MIN_PRIORITY);
        return thread;
    });

    private static final ConcurrentLinkedQueue<BuiltTile> READY_UPLOAD = new ConcurrentLinkedQueue<>();
    private static volatile String activeDimension = "";
    private static volatile int nearViewDistance = 10;
    private static volatile boolean pendingClear;
    private static boolean f8Pressed;
    private static Object observedLevel;

    private DistantTerrain() {}

    record TileKey(int level, int tileX, int tileZ) {
        int stepBlocks() {
            return 4 << level;
        }

        int spanBlocks() {
            return TILE_SIDE * stepBlocks();
        }

        long originBlockX() {
            return (long) tileX * spanBlocks();
        }

        long originBlockZ() {
            return (long) tileZ * spanBlocks();
        }
    }

    record DecodedTile(
            TileKey key,
            short[] surfaceY,
            byte[] waterDepth,
            byte[] colorR,
            byte[] colorG,
            byte[] colorB,
            byte[] flags) {}

    record BuiltTile(
            String dimension,
            TileKey key,
            int nearViewDistance,
            ByteBuffer vertices,
            int vertexCount,
            float minY,
            float maxY) {}

    sealed interface PacketEvent permits TileFrame, ClearFrame {}

    record TileFrame(String dimension, TileKey key, int nearViewDistance, byte[] compressed) implements PacketEvent {}

    record ClearFrame(String dimension) implements PacketEvent {}

    static void register() {
        config = DistantTerrainConfig.load();
        DistantTerrainRenderer.register();
        PayloadTypeRegistry.serverboundPlay().register(RequestPayload.TYPE, RequestPayload.CODEC);
        PayloadTypeRegistry.clientboundPlay().register(TilePayload.TYPE, TilePayload.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(TilePayload.TYPE, (packet, context) -> {
            if (!Companion.canUseDistantTerrainLod()) return;
            var event = decodePacket(packet.bytes());
            if (event == null) return;
            if (event instanceof ClearFrame clear) {
                activeDimension = clear.dimension();
                READY_UPLOAD.clear();
                pendingClear = true;
                return;
            }
            if (event instanceof TileFrame frame) {
                if (activeDimension.isEmpty()) activeDimension = frame.dimension();
                if (!frame.dimension().equals(activeDimension)) {
                    activeDimension = frame.dimension();
                    READY_UPLOAD.clear();
                    pendingClear = true;
                }
                nearViewDistance = Math.max(2, frame.nearViewDistance());
                WORKERS.execute(() -> {
                    var decoded = decodeTileRaw(frame.key(), frame.compressed());
                    if (decoded == null) return;
                    var mesh = buildMesh(frame.dimension(), frame.nearViewDistance(), decoded);
                    if (mesh != null) {
                        READY_UPLOAD.offer(mesh);
                    }
                });
            }
        });
        ClientTickEvents.END_CLIENT_TICK.register(DistantTerrain::onClientTick);
    }

    private static void onClientTick(Minecraft client) {
        if (client.level != observedLevel) {
            observedLevel = client.level;
            READY_UPLOAD.clear();
            pendingClear = true;
            if (client.level != null && Companion.canUseDistantTerrainLod()) {
                activeDimension = "";
                request();
            }
        }
        if (client.level == null || !Companion.canUseDistantTerrainLod()) {
            f8Pressed = false;
            return;
        }
        boolean down = InputConstants.isKeyDown(InputConstants.KEY_F8);
        if (down && !f8Pressed && client.gui.screen() == null) {
            var cfg = ensureConfig();
            boolean shift = InputConstants.isKeyDown(InputConstants.KEY_LSHIFT)
                    || InputConstants.isKeyDown(InputConstants.KEY_RSHIFT);
            if (shift) {
                cfg.cycleQuality();
            } else {
                cfg.cycleDistance();
            }
            cfg.save();
            READY_UPLOAD.clear();
            pendingClear = true;
            request();
            if (client.player != null) {
                String msg = cfg.distanceChunks() == 0
                        ? "Distant Terrain: Off (F8 to enable)"
                        : "Distant Terrain: " + cfg.distanceChunks() + " chunks ("
                                + cfg.quality().label + ", Shift+F8 quality)";
                client.player.sendOverlayMessage(Component.literal(msg));
            }
        }
        f8Pressed = down;
    }

    static DistantTerrainConfig ensureConfig() {
        var current = config;
        if (current == null) {
            current = DistantTerrainConfig.load();
            config = current;
        }
        return current;
    }

    static int configuredDistanceChunks() {
        return ensureConfig().distanceChunks();
    }

    static int nearViewDistance() {
        return nearViewDistance;
    }

    static String activeDimension() {
        return activeDimension;
    }

    static boolean consumePendingClear() {
        if (!pendingClear) return false;
        pendingClear = false;
        return true;
    }

    static BuiltTile pollReadyTile() {
        return READY_UPLOAD.poll();
    }

    static void request() {
        var client = Minecraft.getInstance();
        if (!Companion.canUseDistantTerrainLod() || client.getConnection() == null) return;
        var cfg = ensureConfig();
        byte[] payload = encodeRequest(cfg.distanceChunks(), cfg.quality().minCellBlocks);
        client.getConnection().send(new ServerboundCustomPayloadPacket(new RequestPayload(payload)));
    }

    static void clear() {
        activeDimension = "";
        observedLevel = null;
        READY_UPLOAD.clear();
        pendingClear = true;
    }

    static byte[] encodeRequest(int distanceChunks, int minCellBlocks) {
        int clampedDist = DistantTerrainConfig.clampDistance(distanceChunks);
        return ByteBuffer.allocate(4)
                .put((byte) WIRE_VERSION)
                .putShort((short) clampedDist)
                .put((byte) Math.max(4, Math.min(16, minCellBlocks)))
                .array();
    }

    static PacketEvent decodePacket(byte[] bytes) {
        if (bytes == null || bytes.length < 4) return null;
        var buf = ByteBuffer.wrap(bytes);
        int version = buf.get() & 0xFF;
        if (version != WIRE_VERSION) return null;
        int op = buf.get() & 0xFF;
        int dimLen = buf.getShort() & 0xFFFF;
        if (dimLen == 0 || dimLen > 128 || buf.remaining() < dimLen) return null;
        byte[] dimBytes = new byte[dimLen];
        buf.get(dimBytes);
        String dim = new String(dimBytes, StandardCharsets.UTF_8);

        if (op == OP_CLEAR_DIMENSION) {
            return new ClearFrame(dim);
        }
        if (op != OP_TILE || buf.remaining() < 15) return null;
        int level = buf.get() & 0xFF;
        if (level > MAX_LEVEL) return null;
        int tileX = buf.getInt();
        int tileZ = buf.getInt();
        int nearVd = buf.getShort() & 0xFFFF;
        int compressedLen = buf.getInt();
        if (compressedLen <= 0 || compressedLen > MAX_COMPRESSED_BYTES || buf.remaining() < compressedLen) {
            return null;
        }
        byte[] compressed = new byte[compressedLen];
        buf.get(compressed);
        return new TileFrame(dim, new TileKey(level, tileX, tileZ), nearVd, compressed);
    }

    static DecodedTile decodeTileRaw(TileKey key, byte[] compressed) {
        byte[] raw = inflateRaw(compressed);
        if (raw == null) return null;

        short[] surfaceY = new short[TILE_CELLS];
        int[] cursor = {0};
        for (int i = 0; i < TILE_CELLS; i++) {
            int x = i & (TILE_SIDE - 1);
            int z = i / TILE_SIDE;
            int pred = x > 0 ? surfaceY[i - 1] : (z > 0 ? surfaceY[i - TILE_SIDE] : 64);
            Integer diff = readVarintZigzag(raw, cursor);
            if (diff == null) return null;
            int y = pred + diff;
            if (y < Short.MIN_VALUE) y = Short.MIN_VALUE;
            if (y > Short.MAX_VALUE) y = Short.MAX_VALUE;
            surfaceY[i] = (short) y;
        }

        int pos = cursor[0];
        if (raw.length - pos != TILE_CELLS * 5) return null;
        byte[] waterDepth = new byte[TILE_CELLS];
        byte[] colorR = new byte[TILE_CELLS];
        byte[] colorG = new byte[TILE_CELLS];
        byte[] colorB = new byte[TILE_CELLS];
        byte[] flags = new byte[TILE_CELLS];
        System.arraycopy(raw, pos, waterDepth, 0, TILE_CELLS);
        pos += TILE_CELLS;
        System.arraycopy(raw, pos, colorR, 0, TILE_CELLS);
        pos += TILE_CELLS;
        System.arraycopy(raw, pos, colorG, 0, TILE_CELLS);
        pos += TILE_CELLS;
        System.arraycopy(raw, pos, colorB, 0, TILE_CELLS);
        pos += TILE_CELLS;
        System.arraycopy(raw, pos, flags, 0, TILE_CELLS);
        return new DecodedTile(key, surfaceY, waterDepth, colorR, colorG, colorB, flags);
    }

    private static byte[] inflateRaw(byte[] compressed) {
        var inflater = new Inflater(true);
        try {
            inflater.setInput(compressed);
            var out = new ByteArrayOutputStream(TILE_CELLS * 7);
            byte[] chunk = new byte[4096];
            while (!inflater.finished()) {
                int count = inflater.inflate(chunk);
                if (count == 0) {
                    if (inflater.needsInput() || inflater.needsDictionary()) break;
                    return null;
                }
                if (out.size() + count > MAX_UNCOMPRESSED_BYTES) return null;
                out.write(chunk, 0, count);
            }
            return out.toByteArray();
        } catch (DataFormatException error) {
            LOGGER.debug("Invalid distant LOD tile stream", error);
            return null;
        } finally {
            inflater.end();
        }
    }

    private static Integer readVarintZigzag(byte[] raw, int[] cursor) {
        int pos = cursor[0];
        int value = 0;
        int shift = 0;
        while (pos < raw.length && shift < 35) {
            int b = raw[pos++] & 0xFF;
            value |= (b & 0x7F) << shift;
            if ((b & 0x80) == 0) {
                cursor[0] = pos;
                return (value >>> 1) ^ -(value & 1);
            }
            shift += 7;
        }
        return null;
    }

    /**
     * Builds a watertight voxel-column + cliff-skirt quad mesh in tile-local coordinates
     * using {@code DefaultVertexFormat.POSITION_COLOR} (16 bytes/vertex).
     */
    static BuiltTile buildMesh(String dimension, int nearVd, DecodedTile tile) {
        int step = tile.key().stepBlocks();
        int borderSkirt = Math.max(step, 16);
        short[] ys = tile.surfaceY();
        byte[] flags = tile.flags();

        // Count quads first so we allocate one exact direct ByteBuffer (zero copies on GPU upload).
        int quadCount = 0;
        for (int z = 0; z < TILE_SIDE; z++) {
            for (int x = 0; x < TILE_SIDE; x++) {
                int idx = z * TILE_SIDE + x;
                if ((flags[idx] & FLAG_VOID) != 0) continue;
                int y = ys[idx];
                quadCount++; // top
                if (sideDrop(ys, flags, x - 1, z, y, borderSkirt) > 0) quadCount++;
                if (sideDrop(ys, flags, x + 1, z, y, borderSkirt) > 0) quadCount++;
                if (sideDrop(ys, flags, x, z - 1, y, borderSkirt) > 0) quadCount++;
                if (sideDrop(ys, flags, x, z + 1, y, borderSkirt) > 0) quadCount++;
            }
        }
        if (quadCount == 0) return null;

        int vertexCount = quadCount * 4;
        ByteBuffer buf = ByteBuffer.allocateDirect(vertexCount * VERTEX_BYTES).order(ByteOrder.nativeOrder());
        float minY = Float.POSITIVE_INFINITY;
        float maxY = Float.NEGATIVE_INFINITY;
        float yBias = -0.25f * tile.key().level();

        for (int z = 0; z < TILE_SIDE; z++) {
            float z0 = z * (float) step;
            float z1 = z0 + step;
            for (int x = 0; x < TILE_SIDE; x++) {
                int idx = z * TILE_SIDE + x;
                int fl = flags[idx] & 0xFF;
                if ((fl & FLAG_VOID) != 0) continue;

                float x0 = x * (float) step;
                float x1 = x0 + step;
                int yInt = ys[idx];
                float yTop = yInt + yBias;

                int baseR = tile.colorR()[idx] & 0xFF;
                int baseG = tile.colorG()[idx] & 0xFF;
                int baseB = tile.colorB()[idx] & 0xFF;
                boolean emissive = (fl & FLAG_EMISSIVE) != 0;
                // Alpha < 0.5 signals emissive in distant_terrain.fsh (immune to night darkening).
                byte alpha = emissive ? (byte) 0 : (byte) 255;

                // Subtle directional slope highlight on top face so mountains read crisply at 2,048 RD.
                int nWest = neighborHeightOrSelf(ys, flags, x - 1, z, yInt);
                int nNorth = neighborHeightOrSelf(ys, flags, x, z - 1, yInt);
                float slopeShade = Math.max(0.84f, Math.min(1.08f, 1.0f + ((yInt - nWest) + (yInt - nNorth)) * 0.012f));
                byte topR = scaleChannel(baseR, slopeShade);
                byte topG = scaleChannel(baseG, slopeShade);
                byte topB = scaleChannel(baseB, slopeShade);

                // Top (+Y) CCW
                putQuad(buf,
                        x0, yTop, z0,
                        x0, yTop, z1,
                        x1, yTop, z1,
                        x1, yTop, z0,
                        topR, topG, topB, alpha);
                if (yTop > maxY) maxY = yTop;
                if (yTop < minY) minY = yTop;

                // Side faces: slightly rock-tinted dark shade on tall cliffs, Minecraft face lighting.
                byte xR = scaleChannel(baseR, 0.68f);
                byte xG = scaleChannel(baseG, 0.68f);
                byte xB = scaleChannel(baseB, 0.68f);
                byte zR = scaleChannel(baseR, 0.80f);
                byte zG = scaleChannel(baseG, 0.80f);
                byte zB = scaleChannel(baseB, 0.80f);

                int dropW = sideDrop(ys, flags, x - 1, z, yInt, borderSkirt);
                if (dropW > 0) {
                    float yBot = yTop - dropW;
                    putQuad(buf, x0, yTop, z0, x0, yBot, z0, x0, yBot, z1, x0, yTop, z1, xR, xG, xB, alpha);
                    if (yBot < minY) minY = yBot;
                }
                int dropE = sideDrop(ys, flags, x + 1, z, yInt, borderSkirt);
                if (dropE > 0) {
                    float yBot = yTop - dropE;
                    putQuad(buf, x1, yTop, z1, x1, yBot, z1, x1, yBot, z0, x1, yTop, z0, xR, xG, xB, alpha);
                    if (yBot < minY) minY = yBot;
                }
                int dropN = sideDrop(ys, flags, x, z - 1, yInt, borderSkirt);
                if (dropN > 0) {
                    float yBot = yTop - dropN;
                    putQuad(buf, x1, yTop, z0, x1, yBot, z0, x0, yBot, z0, x0, yTop, z0, zR, zG, zB, alpha);
                    if (yBot < minY) minY = yBot;
                }
                int dropS = sideDrop(ys, flags, x, z + 1, yInt, borderSkirt);
                if (dropS > 0) {
                    float yBot = yTop - dropS;
                    putQuad(buf, x0, yTop, z1, x0, yBot, z1, x1, yBot, z1, x1, yTop, z1, zR, zG, zB, alpha);
                    if (yBot < minY) minY = yBot;
                }
            }
        }
        buf.flip();
        return new BuiltTile(dimension, tile.key(), nearVd, buf, vertexCount, minY, maxY);
    }

    private static int neighborHeightOrSelf(short[] ys, byte[] flags, int nx, int nz, int selfY) {
        if (nx < 0 || nx >= TILE_SIDE || nz < 0 || nz >= TILE_SIDE) return selfY;
        int nIdx = nz * TILE_SIDE + nx;
        if ((flags[nIdx] & FLAG_VOID) != 0) return selfY;
        return ys[nIdx];
    }

    private static int sideDrop(short[] ys, byte[] flags, int nx, int nz, int y, int borderSkirt) {
        if (nx < 0 || nx >= TILE_SIDE || nz < 0 || nz >= TILE_SIDE) {
            return borderSkirt;
        }
        int nIdx = nz * TILE_SIDE + nx;
        if ((flags[nIdx] & FLAG_VOID) != 0) {
            return borderSkirt;
        }
        return y - ys[nIdx];
    }

    private static byte scaleChannel(int value, float factor) {
        int scaled = Math.round(value * factor);
        if (scaled < 0) scaled = 0;
        if (scaled > 255) scaled = 255;
        return (byte) scaled;
    }

    private static void putQuad(
            ByteBuffer buf,
            float x0, float y0, float z0,
            float x1, float y1, float z1,
            float x2, float y2, float z2,
            float x3, float y3, float z3,
            byte r, byte g, byte b, byte a) {
        putVertex(buf, x0, y0, z0, r, g, b, a);
        putVertex(buf, x1, y1, z1, r, g, b, a);
        putVertex(buf, x2, y2, z2, r, g, b, a);
        putVertex(buf, x3, y3, z3, r, g, b, a);
    }

    private static void putVertex(ByteBuffer buf, float x, float y, float z, byte r, byte g, byte b, byte a) {
        buf.putFloat(x).putFloat(y).putFloat(z).put(r).put(g).put(b).put(a);
    }

    /** Evicts the farthest tiles once the resident GPU map exceeds {@link #MAX_RESIDENT_TILES}. */
    static <T> List<T> evictFarthest(Map<TileKey, T> map, double camX, double camZ) {
        if (map.size() <= MAX_RESIDENT_TILES) return List.of();
        int removeCount = map.size() - (MAX_RESIDENT_TILES - 64);
        var entries = new ArrayList<>(map.keySet());
        entries.sort(Comparator.comparingDouble((TileKey k) -> {
            double midX = k.originBlockX() + k.spanBlocks() * 0.5 - camX;
            double midZ = k.originBlockZ() + k.spanBlocks() * 0.5 - camZ;
            return -(midX * midX + midZ * midZ);
        }));
        var evicted = new ArrayList<T>(removeCount);
        for (int i = 0; i < removeCount && i < entries.size(); i++) {
            T removed = map.remove(entries.get(i));
            if (removed != null) evicted.add(removed);
        }
        return evicted;
    }

    record RequestPayload(byte[] bytes) implements CustomPacketPayload {
        static final Type<RequestPayload> TYPE =
                new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "distant_lod_request"));
        static final StreamCodec<FriendlyByteBuf, RequestPayload> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new RequestPayload(bytes);
                });

        @Override
        public Type<RequestPayload> type() {
            return TYPE;
        }
    }

    record TilePayload(byte[] bytes) implements CustomPacketPayload {
        static final Type<TilePayload> TYPE =
                new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "distant_lod_tile"));
        static final StreamCodec<FriendlyByteBuf, TilePayload> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new TilePayload(bytes);
                });

        @Override
        public Type<TilePayload> type() {
            return TYPE;
        }
    }
}
