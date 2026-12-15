package dev.moddedmc.companion;

import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Properties;
import java.util.zip.Deflater;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class DistantTerrainTest {
    private static byte[] compressRaw(byte[] raw) {
        var deflater = new Deflater(Deflater.BEST_SPEED, true);
        deflater.setInput(raw);
        deflater.finish();
        var out = new ByteArrayOutputStream();
        byte[] buf = new byte[1024];
        while (!deflater.finished()) {
            int n = deflater.deflate(buf);
            if (n == 0) break;
            out.write(buf, 0, n);
        }
        deflater.end();
        return out.toByteArray();
    }

    private static void writeVarintZigzag(ByteArrayOutputStream out, int diff) {
        int zz = (diff << 1) ^ (diff >> 31);
        while ((zz & ~0x7F) != 0) {
            out.write((zz & 0x7F) | 0x80);
            zz >>>= 7;
        }
        out.write(zz);
    }

    private static byte[] buildWireTile(short[] ys, byte[] water, byte[] r, byte[] g, byte[] b, byte[] flags) {
        var raw = new ByteArrayOutputStream(DistantTerrain.TILE_CELLS * 7);
        for (int i = 0; i < DistantTerrain.TILE_CELLS; i++) {
            int x = i & (DistantTerrain.TILE_SIDE - 1);
            int z = i / DistantTerrain.TILE_SIDE;
            int pred = x > 0 ? ys[i - 1] : (z > 0 ? ys[i - DistantTerrain.TILE_SIDE] : 64);
            writeVarintZigzag(raw, ys[i] - pred);
        }
        raw.writeBytes(water);
        raw.writeBytes(r);
        raw.writeBytes(g);
        raw.writeBytes(b);
        raw.writeBytes(flags);
        return compressRaw(raw.toByteArray());
    }

    @Test void tilePacketDecodeAndMeshGeneration() {
        short[] ys = new short[DistantTerrain.TILE_CELLS];
        byte[] water = new byte[DistantTerrain.TILE_CELLS];
        byte[] r = new byte[DistantTerrain.TILE_CELLS];
        byte[] g = new byte[DistantTerrain.TILE_CELLS];
        byte[] b = new byte[DistantTerrain.TILE_CELLS];
        byte[] flags = new byte[DistantTerrain.TILE_CELLS];
        for (int z = 0; z < DistantTerrain.TILE_SIDE; z++) {
            for (int x = 0; x < DistantTerrain.TILE_SIDE; x++) {
                int i = z * DistantTerrain.TILE_SIDE + x;
                ys[i] = (short) (64 + (x / 4) * 5 - (z / 8) * 3);
                r[i] = (byte) 95;
                g[i] = (byte) 155;
                b[i] = (byte) 70;
                flags[i] = (byte) (x == 0 && z == 0 ? DistantTerrain.FLAG_VOID : 0xF0);
            }
        }
        byte[] compressed = buildWireTile(ys, water, r, g, b, flags);
        byte[] dim = "minecraft:overworld".getBytes(StandardCharsets.UTF_8);
        byte[] frame = ByteBuffer.allocate(4 + dim.length + 15 + compressed.length)
                .put((byte) DistantTerrain.WIRE_VERSION)
                .put((byte) DistantTerrain.OP_TILE)
                .putShort((short) dim.length)
                .put(dim)
                .put((byte) 3)
                .putInt(-2)
                .putInt(5)
                .putShort((short) 10)
                .putInt(compressed.length)
                .put(compressed)
                .array();

        var parsed = DistantTerrain.decodePacket(frame);
        assertInstanceOf(DistantTerrain.TileFrame.class, parsed);
        var tileFrame = (DistantTerrain.TileFrame) parsed;
        assertEquals("minecraft:overworld", tileFrame.dimension());
        assertEquals(new DistantTerrain.TileKey(3, -2, 5), tileFrame.key());
        assertEquals(10, tileFrame.nearViewDistance());

        var decoded = DistantTerrain.decodeTileRaw(tileFrame.key(), tileFrame.compressed());
        assertNotNull(decoded);
        assertArrayEquals(ys, decoded.surfaceY());
        assertArrayEquals(r, decoded.colorR());
        assertArrayEquals(flags, decoded.flags());

        var mesh = DistantTerrain.buildMesh(tileFrame.dimension(), tileFrame.nearViewDistance(), decoded);
        assertNotNull(mesh);
        assertTrue(mesh.vertexCount() > (DistantTerrain.TILE_CELLS - 1) * 4, "mesh must include top faces and cliff skirts");
        assertEquals(mesh.vertexCount() * DistantTerrain.VERTEX_BYTES, mesh.vertices().remaining());
    }

    @Test void clearPacketAndRejectInvalidPackets() {
        byte[] dim = "minecraft:the_nether".getBytes(StandardCharsets.UTF_8);
        byte[] clear = ByteBuffer.allocate(4 + dim.length)
                .put((byte) DistantTerrain.WIRE_VERSION)
                .put((byte) DistantTerrain.OP_CLEAR_DIMENSION)
                .putShort((short) dim.length)
                .put(dim)
                .array();
        var parsed = DistantTerrain.decodePacket(clear);
        assertEquals(new DistantTerrain.ClearFrame("minecraft:the_nether"), parsed);
        assertNull(DistantTerrain.decodePacket(new byte[] {99, 1, 0, 1, 'a'}));
        assertNull(DistantTerrain.decodePacket(new byte[] {1, 1, 0, 0}));
    }

    @Test void configClampingAndCyclingUpTo2048() {
        var props = new Properties();
        props.setProperty("distance_chunks", "4096");
        props.setProperty("quality", "ultra");
        var cfg = DistantTerrainConfig.parse(props);
        assertEquals(2048, cfg.distanceChunks());
        assertEquals(DistantTerrainConfig.Quality.ULTRA, cfg.quality());

        assertEquals(0, cfg.cycleDistance());
        assertEquals(128, cfg.cycleDistance());
        assertEquals(256, cfg.cycleDistance());
        assertEquals(512, cfg.cycleDistance());
        assertEquals(1024, cfg.cycleDistance());
        assertEquals(1536, cfg.cycleDistance());
        assertEquals(2048, cfg.cycleDistance());
        assertEquals(DistantTerrainConfig.Quality.ECO, cfg.cycleQuality());
        assertEquals(DistantTerrainConfig.Quality.BALANCED, cfg.cycleQuality());
    }
}
