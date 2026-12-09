package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class WorldMeshesTest {
    private static void id(ByteBuffer buffer, String value) {
        byte[] bytes = value.getBytes(StandardCharsets.US_ASCII);
        buffer.putShort((short) bytes.length).put(bytes);
    }

    private static byte[] packet(int version, int operation, int lighting, String texture,
                                 int secondAnchor, float coordinate, float weight) {
        ByteBuffer buffer = ByteBuffer.allocate(512);
        buffer.put((byte) version);
        id(buffer, "test:wire");
        id(buffer, "minecraft:overworld");
        buffer.put((byte) operation);
        if (operation == 1) {
            id(buffer, texture);
            buffer.putInt(0xffaabbcc).putDouble(10.5).putDouble(20.5).putDouble(30.5);
            buffer.put((byte) lighting);
            buffer.putInt(10).putInt(20).putInt(30);
            buffer.putInt(secondAnchor).putInt(20).putInt(30);
            buffer.putShort((short) 1);
            for (float[] vertex : new float[][] {
                    {0, 0, 0, 0, 0}, {coordinate, 0, 0, 1, 0},
                    {1, 1, 0, 1, 1}, {0, 1, 0, 0, 1}
            }) for (float value : vertex) buffer.putFloat(value);
            buffer.putFloat(0).putFloat(.25f).putFloat(weight).putFloat(1);
        }
        return Arrays.copyOf(buffer.array(), buffer.position());
    }

    private static byte[] packet(int lighting, float weight) {
        return packet(1, 1, lighting, "test:textures/wire.png", 12, 1, weight);
    }

    @Test void decodesPublicGeometryAndClear() {
        for (int mode = 0; mode <= 3; mode++) {
            var update = WorldMeshes.decode(packet(mode, .75f));
            assertNotNull(update);
            assertEquals("test:wire", update.key().toString());
            assertEquals("minecraft:overworld", update.dimension().toString());
            var mesh = update.geometry();
            assertEquals("test:textures/wire.png", mesh.texture().toString());
            assertEquals(new Vec3(10.5, 20.5, 30.5), mesh.origin());
            assertEquals(new BlockPos(10, 20, 30), mesh.first());
            assertEquals(new BlockPos(12, 20, 30), mesh.second());
            assertEquals(0xffaabbcc, mesh.color());
            assertEquals(mode, mesh.lighting());
            var quad = mesh.quads().getFirst();
            assertEquals(1f, quad.nz());
            assertEquals(java.util.List.of(0f, .25f, .75f, 1f), quad.weights());
        }
        var clear = WorldMeshes.decode(packet(1, 0, 0, "", 0, 0, 0));
        assertNotNull(clear);
        assertNull(clear.geometry());
    }

    @Test void rejectsInvalidOrTrailingData() {
        byte[] valid = packet(2, .75f);
        assertNull(WorldMeshes.decode(Arrays.copyOf(valid, valid.length - 1)));
        assertNull(WorldMeshes.decode(Arrays.copyOf(valid, valid.length + 1)));
        assertNull(WorldMeshes.decode(packet(2, 1, 2, "test:textures/wire.png", 12, 1, 0)));
        assertNull(WorldMeshes.decode(packet(1, 2, 2, "test:textures/wire.png", 12, 1, 0)));
        assertNull(WorldMeshes.decode(packet(4, .75f)));
        assertNull(WorldMeshes.decode(packet(2, Float.NaN)));
        assertNull(WorldMeshes.decode(packet(2, -0.1f)));
        assertNull(WorldMeshes.decode(packet(2, 1.1f)));
        assertNull(WorldMeshes.decode(packet(1, 1, 2, "test:textures/../wire.png", 12, 1, 0)));
        assertNull(WorldMeshes.decode(packet(1, 1, 2, "test:wire.png", 12, 1, 0)));
        assertNull(WorldMeshes.decode(packet(1, 1, 2, "test:textures/wire.png", 300, 1, 0)));
        assertNull(WorldMeshes.decode(packet(1, 1, 2, "test:textures/wire.png", 12, Float.NaN, 0)));
        assertNull(WorldMeshes.decode(packet(1, 1, 2, "test:textures/wire.png", 12, 257, 0)));
        assertNull(WorldMeshes.decode(packet(1, 1, 2, "test:textures/wire.png", 12, 0, 0)));
        byte[] clear = packet(1, 0, 0, "", 0, 0, 0);
        assertNull(WorldMeshes.decode(Arrays.copyOf(clear, clear.length + 1)));
    }

    @Test void anchorLightInterpolatesComponentsIndependentlyWithTruncation() {
        int first = LightCoordsUtil.pack(15, 0);
        int second = LightCoordsUtil.pack(0, 15);
        assertEquals(first, WorldMeshes.interpolateLight(first, second, 0));
        assertEquals(LightCoordsUtil.pack(11, 3), WorldMeshes.interpolateLight(first, second, .25f));
        assertEquals(LightCoordsUtil.pack(7, 7), WorldMeshes.interpolateLight(first, second, .5f));
        assertEquals(second, WorldMeshes.interpolateLight(first, second, 1));
    }

    @Test void partialCarrierLightRetainsDirectSkyAndAttenuatesOtherLight() {
        int bright = LightCoordsUtil.pack(15, 15);
        assertEquals(LightCoordsUtil.pack(14, 15), WorldMeshes.incomingLight(bright, Direction.UP));
        assertEquals(LightCoordsUtil.pack(14, 14), WorldMeshes.incomingLight(bright, Direction.EAST));
        assertEquals(LightCoordsUtil.pack(2, 7),
                WorldMeshes.incomingLight(LightCoordsUtil.pack(3, 8), Direction.UP));
        assertEquals(0, WorldMeshes.incomingLight(0, Direction.DOWN));
    }
}
