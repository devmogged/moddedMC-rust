package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class PrivateMeshesTest {
    private static void id(ByteBuffer buffer, String value) {
        byte[] bytes = value.getBytes(StandardCharsets.US_ASCII);
        buffer.putShort((short) bytes.length).put(bytes);
    }

    private static byte[] packet(int ttl, int flags, String texture, float coordinate) {
        return packet(1, ttl, flags, texture, coordinate);
    }

    private static byte[] packet(int version, int ttl, int flags, String texture, float coordinate) {
        ByteBuffer buffer = ByteBuffer.allocate(512);
        buffer.put((byte) version);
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
            if (version == 3) buffer.putDouble(coordinate).putDouble(.25).putDouble(-.5);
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

    @Test void v2LightFlagsAreOptInAndBounded() {
        var lit = PrivateMeshes.decode(packet(2, 3, 15, "test:textures/wire.png", 1));
        assertNotNull(lit);
        assertTrue(lit.geometry().worldLight());
        assertTrue(lit.geometry().stripLight());
        assertTrue(lit.geometry().firstPersonOnly());
        assertFalse(PrivateMeshes.decode(packet(3, 1, "test:textures/wire.png", 1)).geometry().worldLight());
        assertNull(PrivateMeshes.decode(packet(2, 3, 8, "test:textures/wire.png", 1)));
        assertNull(PrivateMeshes.decode(packet(2, 3, 16, "test:textures/wire.png", 1)));
        assertNull(PrivateMeshes.decode(packet(3, 3, 0, "test:textures/wire.png", 1)));
        var quad = lit.geometry().quads().getFirst();
        assertEquals(PrivateMeshes.lightPosition(lit.geometry(), quad, 0),
                PrivateMeshes.lightPosition(lit.geometry(), quad, 1));
        assertEquals(PrivateMeshes.lightPosition(lit.geometry(), quad, 2),
                PrivateMeshes.lightPosition(lit.geometry(), quad, 3));
        assertNotEquals(PrivateMeshes.lightPosition(lit.geometry(), quad, 0),
                PrivateMeshes.lightPosition(lit.geometry(), quad, 2));
    }

    @Test void explicitLightSamplesApplyToAllVerticesAndFollowInterpolation() {
        var before = PrivateMeshes.decode(packet(3, 3, 6, "test:textures/wire.png", 1)).geometry();
        var after = PrivateMeshes.decode(packet(3, 3, 6, "test:textures/wire.png", 2)).geometry();
        var blended = PrivateMeshes.blend(before, after, .5);
        var quad = blended.quads().getFirst();
        for (int i = 0; i < 4; i++) {
            assertEquals(new Vec3(11.5, 20.25, 29.5), PrivateMeshes.lightPosition(blended, quad, i));
        }
        byte[] valid = packet(3, 3, 2, "test:textures/wire.png", 1);
        assertNull(PrivateMeshes.decode(Arrays.copyOf(valid, valid.length - 1)));
        assertNull(PrivateMeshes.decode(packet(3, 3, 10, "test:textures/wire.png", 1)));
        ByteBuffer.wrap(valid).putDouble(valid.length - 24, Double.NaN);
        assertNull(PrivateMeshes.decode(valid));
    }

    @Test void interpolationRefreshAndSnap() {
        var before = PrivateMeshes.decode(packet(2, 3, 6, "test:textures/wire.png", 1)).geometry();
        var after = PrivateMeshes.decode(packet(2, 3, 6, "test:textures/wire.png", 2)).geometry();
        var first = PrivateMeshes.replace(null, before, 0, 3);
        var next = PrivateMeshes.replace(first, after, 100, 4);
        assertEquals(before, next.sample(100));
        assertEquals(1.5f, next.sample(25_000_100L).quads().getFirst().vertices().get(1).x());
        assertEquals(after, next.sample(50_000_100L));
        var refresh = PrivateMeshes.replace(next, after, 25_000_100L, 5);
        assertEquals(1.5f, refresh.sample(25_000_100L).quads().getFirst().vertices().get(1).x());
        var retarget = PrivateMeshes.replace(refresh, before, 25_000_100L, 6);
        assertEquals(1.5f, retarget.sample(25_000_100L).quads().getFirst().vertices().get(1).x());
        var snap = PrivateMeshes.decode(packet(2, 3, 2, "test:textures/wire.png", 3)).geometry();
        assertEquals(snap, PrivateMeshes.replace(retarget, snap, 25_000_100L, 7).sample(25_000_100L));
        var changed = PrivateMeshes.decode(packet(2, 3, 6, "test:textures/other.png", 3)).geometry();
        assertEquals(changed, PrivateMeshes.replace(retarget, changed, 25_000_100L, 8).sample(25_000_100L));
    }
}
