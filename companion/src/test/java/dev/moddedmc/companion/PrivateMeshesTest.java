package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class PrivateMeshesTest {
    private static void id(ByteBuffer buffer, String value) {
        byte[] bytes = value.getBytes(StandardCharsets.US_ASCII);
        buffer.putShort((short) bytes.length).put(bytes);
    }

    private static byte[] packet(int ttl, int flags, String texture, float coordinate) {
        ByteBuffer buffer = ByteBuffer.allocate(512);
        buffer.put((byte) 1);
        id(buffer, "test:preview");
        id(buffer, "minecraft:overworld");
        buffer.put((byte) ttl);
        if (ttl != 0) {
            buffer.put((byte) flags);
            id(buffer, texture);
            buffer.putInt(0xffaabbcc).putDouble(10).putDouble(20).putDouble(30).putShort((short) 1);
            for (float[] vertex : new float[][] {
                    {0, 0, 0, 0, 0}, {coordinate, 0, 0, 1, 0},
                    {1, 1, 0, 1, 1}, {0, 1, 0, 0, 1}
            }) for (float value : vertex) buffer.putFloat(value);
        }
        return Arrays.copyOf(buffer.array(), buffer.position());
    }

    @Test void decodesGeometryAndClear() {
        var update = PrivateMeshes.decode(packet(3, 1, "test:textures/wire.png", 1));
        assertNotNull(update);
        assertEquals("test:preview", update.key().toString());
        assertEquals("minecraft:overworld", update.dimension().toString());
        assertEquals(3, update.ttl());
        assertTrue(update.geometry().firstPersonOnly());
        assertEquals(0xffaabbcc, update.geometry().color());
        assertEquals(10, update.geometry().origin().x);
        assertEquals(1, update.geometry().quads().getFirst().nz());
        var clear = PrivateMeshes.decode(packet(0, 0, "", 0));
        assertNotNull(clear);
        assertNull(clear.geometry());
        assertEquals(0, clear.ttl());
    }

    @Test void rejectsMalformedOrUnboundedGeometry() {
        assertNull(PrivateMeshes.decode(packet(41, 1, "test:textures/wire.png", 1)));
        assertNull(PrivateMeshes.decode(packet(3, 2, "test:textures/wire.png", 1)));
        assertNull(PrivateMeshes.decode(packet(3, 1, "test:textures/../wire.png", 1)));
        assertNull(PrivateMeshes.decode(packet(3, 1, "test:wire.png", 1)));
        assertNull(PrivateMeshes.decode(packet(3, 1, "test:textures/wire.png", Float.NaN)));
        assertNull(PrivateMeshes.decode(packet(3, 1, "test:textures/wire.png", 257)));
        assertNull(PrivateMeshes.decode(packet(3, 1, "test:textures/wire.png", 0)));
        byte[] valid = packet(3, 0, "test:textures/wire.png", 1);
        assertNull(PrivateMeshes.decode(Arrays.copyOf(valid, valid.length - 1)));
        assertNull(PrivateMeshes.decode(Arrays.copyOf(valid, valid.length + 1)));
        assertFalse(PrivateMeshes.decode(valid).geometry().firstPersonOnly());
    }
}
