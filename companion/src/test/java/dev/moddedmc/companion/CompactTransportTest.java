package dev.moddedmc.companion;

import io.netty.buffer.Unpooled;
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.List;
import java.util.zip.Deflater;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.protocol.game.VecDelta;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class CompactTransportTest {
    @Test
    void rawDeflateSyncFlushStreamInflatesAcrossMultipleTicks() throws Exception {
        byte[] tick1 = "varint-framed-packet-one-repeated-repeated-repeated".getBytes(StandardCharsets.UTF_8);
        byte[] tick2 = "varint-framed-packet-two-repeated-repeated-repeated".getBytes(StandardCharsets.UTF_8);
        Deflater def = new Deflater(6, true);
        byte[] scratch = new byte[1024];
        byte[] wire1;
        byte[] wire2;
        try {
            def.setInput(tick1);
            var out1 = new ByteArrayOutputStream();
            int n;
            while ((n = def.deflate(scratch, 0, scratch.length, Deflater.SYNC_FLUSH)) > 0) {
                out1.write(scratch, 0, n);
            }
            wire1 = out1.toByteArray();

            def.setInput(tick2);
            var out2 = new ByteArrayOutputStream();
            while ((n = def.deflate(scratch, 0, scratch.length, Deflater.SYNC_FLUSH)) > 0) {
                out2.write(scratch, 0, n);
            }
            wire2 = out2.toByteArray();
        } finally {
            def.end();
        }
        assertTrue(wire2.length < tick2.length, "persistent LZ77 window should compress second tick");

        byte[] inflated = StreamInflateDecoder.inflateChunksForTest(wire1, wire2);
        byte[] expected = new byte[tick1.length + tick2.length];
        System.arraycopy(tick1, 0, expected, 0, tick1.length);
        System.arraycopy(tick2, 0, expected, tick1.length, tick2.length);
        assertArrayEquals(expected, inflated);
    }

    @Test
    void compactChunkV5UniformBatchDecodesBlocksBiomesAndLight() {
        var raw = Unpooled.buffer();
        var buf = new FriendlyByteBuf(raw);
        try {
            buf.writeByte(5); // version v5
            buf.writeVarInt(1);
            buf.writeVarInt(2);
            buf.writeVarInt(0);
            buf.writeVarInt(1);
            buf.writeInt(3);
            buf.writeInt(-2);
            buf.writeByte(2);
            buf.writeByte(0);
            buf.writeVarInt(1);
            buf.writeByte(0);
            buf.writeVarInt(7);
            buf.writeByte(0);
            buf.writeVarInt(0);
            buf.writeByte(0xFF);
            buf.writeVarInt(0);
            buf.writeByte(2);
            buf.writeByte(0);
            buf.writeByte(1);
            buf.writeByte((byte) 0xFF);
            buf.writeByte(0);
            buf.writeByte(0);
            buf.writeVarInt(0);
            buf.writeVarInt(4);
            buf.writeInt(0);

            byte[] payload = new byte[raw.readableBytes()];
            raw.readBytes(payload);
            List<CompactChunk.DecodedChunk> chunks = CompactChunk.decodeBatch(payload, id -> id == 1 ? 15 : 0);
            assertEquals(1, chunks.size());
            var c = chunks.get(0);
            assertEquals(3, c.x());
            assertEquals(-2, c.z());
            assertTrue(c.sections().get(0).uniform());
            assertEquals(1, c.sections().get(0).uniformState());
            assertTrue(c.sections().get(1).uniform());
            assertEquals(0, c.sections().get(1).uniformState());
        } finally {
            raw.release();
        }
    }

    @Test
    void compactChunkReadsPerBlockBiomes() {
        var buf = new FriendlyByteBuf(Unpooled.buffer());
        try {
            buf.writeByte(5); // version v5
            buf.writeVarInt(1); // 1 chunk
            buf.writeVarInt(1); // dict: [0 (air)]
            buf.writeVarInt(0);
            buf.writeInt(3);
            buf.writeInt(-2);
            buf.writeByte(1);
            buf.writeByte(0); // mode 0, dict idx 0
            buf.writeVarInt(0);
            buf.writeByte(4); // 4-bit biomes, 9 of them, over 4096 blocks
            buf.writeVarInt(9);
            for (int id = 0; id < 9; id++) {
                buf.writeVarInt(id);
            }
            buf.writeVarInt(256);
            for (int i = 0; i < 256; i++) {
                buf.writeLong(i);
            }
            buf.writeVarInt(0); // 0 block entities
            buf.writeByte(1);
            buf.writeByte(0);
            buf.writeByte(0);
            buf.writeVarInt(0); // 0 escapes, 4 zero rc bytes
            buf.writeVarInt(4);
            buf.writeInt(0);

            byte[] payload = new byte[buf.readableBytes()];
            buf.readBytes(payload);
            byte[] biomes = CompactChunk.decodeBatch(payload, id -> 0).get(0).sections().get(0).biomeWireNoLen();
            // Width, palette length, 9 ids and 256 longs: vanilla 26.4 has no array length here.
            assertEquals(2 + 9 + 256 * 8, biomes.length);
            assertEquals((byte) 255, biomes[biomes.length - 1]);
        } finally {
            buf.release();
        }
    }

    @Test
    void compactChunkUniformBatchDecodesBlocksBiomesAndLight() {
        var raw = Unpooled.buffer();
        var buf = new FriendlyByteBuf(raw);
        try {
            buf.writeByte(4); // version
            buf.writeVarInt(1); // 1 chunk
            buf.writeVarInt(2); // dict: [0 (air), 1 (stone)]
            buf.writeVarInt(0);
            buf.writeVarInt(1);
            // Chunk (3, -2), 2 sections: sec 0 uniform stone, sec 1 uniform air
            buf.writeInt(3);
            buf.writeInt(-2);
            buf.writeByte(2);
            // sec 0: mode 0, dict idx 1 (stone), biome single 7
            buf.writeByte(0);
            buf.writeVarInt(1);
            buf.writeByte(0);
            buf.writeVarInt(7);
            // sec 1: mode 0, dict idx 0 (air), biome repeat 0xFF
            buf.writeByte(0);
            buf.writeVarInt(0);
            buf.writeByte(0xFF);
            // 0 block entities
            buf.writeVarInt(0);
            // Light headers: 2 sections; sky = [empty, uniform 15], block = [empty, empty]
            buf.writeByte(2);
            buf.writeByte(0);
            buf.writeByte(1);
            buf.writeByte((byte) 0xFF);
            buf.writeByte(0);
            buf.writeByte(0);
            // 0 escapes, 4 zero rc bytes
            buf.writeVarInt(0);
            buf.writeVarInt(4);
            buf.writeInt(0);

            byte[] payload = new byte[raw.readableBytes()];
            raw.readBytes(payload);
            List<CompactChunk.DecodedChunk> chunks = CompactChunk.decodeBatch(payload, id -> id == 1 ? 15 : 0);
            assertEquals(1, chunks.size());
            var c = chunks.get(0);
            assertEquals(3, c.x());
            assertEquals(-2, c.z());
            assertEquals(2, c.sections().size());
            assertTrue(c.sections().get(0).uniform());
            assertEquals(1, c.sections().get(0).uniformState());
            assertTrue(c.sections().get(1).uniform());
            assertEquals(0, c.sections().get(1).uniformState());
            assertArrayEquals(c.sections().get(0).biomeWireNoLen(), c.sections().get(1).biomeWireNoLen());
            assertTrue(c.emptySkyMask().get(0));
            assertTrue(c.emptySkyMask().get(1));
            assertTrue(c.skyMask().get(2));
            assertTrue(c.emptySkyMask().get(3));
            assertEquals(1, c.skyUpdates().size());
            assertEquals((byte) 0xFF, c.skyUpdates().get(0)[0]);
            assertEquals(0, c.blockUpdates().size());
        } finally {
            raw.release();
        }
    }

    @Test
    void compactEntityAnimationPredictsAfterTwoConsecutiveLinearMovesAndStopsOnZero() {
        var map = new HashMap<Integer, CompactEntityAnimation.Entry>();
        var d = new VecDelta.Linear((short) 64, (short) 0, (short) -32);
        CompactEntityAnimation.recordLinearMove(map, 42, d, true, 10);
        assertNull(CompactEntityAnimation.stepPrediction(map, 42, 11));
        CompactEntityAnimation.recordLinearMove(map, 42, d, true, 11);
        assertEquals(d, CompactEntityAnimation.stepPrediction(map, 42, 12));
        assertEquals(d, CompactEntityAnimation.stepPrediction(map, 42, 13));
        CompactEntityAnimation.recordLinearMove(map, 42, new VecDelta.Linear((short) 0, (short) 0, (short) 0), true, 14);
        assertNull(CompactEntityAnimation.stepPrediction(map, 42, 15));

        // Batched identical seeds in the same client tick must arm prediction.
        CompactEntityAnimation.recordLinearMove(map, 99, d, true, 20);
        CompactEntityAnimation.recordLinearMove(map, 99, d, true, 20);
        assertEquals(d, CompactEntityAnimation.stepPrediction(map, 99, 21));

        // Periodic refresh after 120 suppressed moves must preserve the confirmed run.
        for (int t = 22; t <= 140; t++) {
            assertEquals(d, CompactEntityAnimation.stepPrediction(map, 99, t));
        }
        assertNull(CompactEntityAnimation.stepPrediction(map, 99, 141));
        CompactEntityAnimation.recordLinearMove(map, 99, d, true, 141);
        assertEquals(d, CompactEntityAnimation.stepPrediction(map, 99, 142));
    }

    @Test
    void displaySpinExtrapolatesRigidRotationAndClearsOnStop() {
        var map = new HashMap<Integer, DisplaySpin.Spin>();
        var start = java.nio.ByteBuffer.allocate(49)
                .put((byte) 1)
                .putInt(77)
                .putFloat(0f).putFloat(1f).putFloat(0f)
                .putFloat((float) (Math.PI / 20.0)) // 90 deg in 10 ticks
                .putFloat(0f).putFloat(0f).putFloat(0f).putFloat(1f)
                .putFloat(2f).putFloat(0f).putFloat(0f)
                .array();
        assertTrue(DisplaySpin.applyPacket(map, start, 100L));
        var spin = map.get(77);
        assertNotNull(spin);
        var xform = DisplaySpin.evaluate(
                spin, 110L, 0.0f, new org.joml.Vector3f(1f, 1f, 1f), new org.joml.Quaternionf());
        // Rotating (2, 0, 0) by +90 deg around +Y maps to (0, 0, -2)
        assertEquals(0.0f, xform.translation().x(), 1e-3f);
        assertEquals(-2.0f, xform.translation().z(), 1e-3f);

        var stop = java.nio.ByteBuffer.allocate(9).put((byte) 1).putInt(77).putFloat(0f).array();
        assertTrue(DisplaySpin.applyPacket(map, stop, 111L));
        assertNull(map.get(77));
    }
}
