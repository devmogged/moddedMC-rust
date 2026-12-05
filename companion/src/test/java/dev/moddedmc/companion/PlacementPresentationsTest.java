package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;
import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

class PlacementPresentationsTest {
    private static void id(ByteArrayOutputStream out, String value) {
        byte[] bytes = value.getBytes(StandardCharsets.US_ASCII);
        out.writeBytes(ByteBuffer.allocate(2).putShort((short)bytes.length).array());
        out.writeBytes(bytes);
    }

    private static byte[] update(String key, boolean valid, int cue, String texture, double x, double y, double z) {
        var out = new ByteArrayOutputStream();
        out.write(1);
        id(out, key);
        id(out, "minecraft:overworld");
        out.write(8);
        out.write(valid ? 1 : 0);
        out.write(cue);
        out.writeBytes(ByteBuffer.allocate(4).putFloat(0.75f).array());
        out.write(1);
        if (cue == 2) id(out, texture);
        out.writeBytes(ByteBuffer.allocate(24).putDouble(x).putDouble(y).putDouble(z).array());
        return out.toByteArray();
    }

    private static byte[] clear(String key) {
        var out = new ByteArrayOutputStream();
        out.write(1);
        id(out, key);
        id(out, "minecraft:overworld");
        out.write(0);
        return out.toByteArray();
    }

    @Test
    void decodesBoundedTargetAndCue() {
        var decoded = PlacementPresentations.decode(update("test:ghost", true, 2,
                "test:textures/placement.png", 1.5, 64.0, -8.25));
        assertNotNull(decoded);
        assertEquals(8, decoded.ttl());
        assertTrue(decoded.valid());
        assertEquals(2, decoded.cue());
        assertEquals(0.75f, decoded.opacity());
        assertTrue(decoded.pulse());
        assertEquals(64.0, decoded.target().y);
        assertNull(PlacementPresentations.decode(update("test:ghost", true, 2,
                "test:placement.png", 1.0, 2.0, 3.0)));
        assertNull(PlacementPresentations.decode(update("test:ghost", true, 3, "", 1.0, 2.0, 3.0)));
        assertNull(PlacementPresentations.decode(update("test:ghost", true, 0, "", Double.NaN, 2.0, 3.0)));
        assertEquals(0, PlacementPresentations.decode(clear("test:ghost")).ttl());
        var malformedOpacity = update("test:ghost", true, 0, "", 1.0, 2.0, 3.0);
        ByteBuffer.wrap(malformedOpacity, 1 + 2 + "test:ghost".length() + 2 + "minecraft:overworld".length() + 3, 4)
                .putFloat(Float.NaN);
        assertNull(PlacementPresentations.decode(malformedOpacity));
    }

    @Test
    void animationMatchesPonderClockAndActivationRates() {
        assertEquals(0.35, PlacementPresentations.alpha(10, 0), 1e-6);
        assertEquals(0.75, PlacementPresentations.alpha(10, 1250), 1e-6);
        assertEquals(0.175, PlacementPresentations.alpha(5, 0), 1e-6);
        assertEquals(0.2625, PlacementPresentations.alpha(10, 0, 0.75f), 1e-6);
        assertEquals(0.75, PlacementPresentations.alpha(10, 0, 0.75f, false), 1e-6);
        int activation = 0;
        for (int i = 0; i < 20; i++) activation = PlacementPresentations.advanceActivation(activation, true);
        assertEquals(10, activation);
        assertEquals(8, PlacementPresentations.advanceActivation(activation, false));
        assertEquals(0, PlacementPresentations.advanceActivation(1, false));
    }

    @Test
    void cueChaseWrapsAndQuantizesSixteenDirections() {
        double current = Math.PI - 0.1;
        double target = -Math.PI + 0.1;
        double chased = PlacementPresentations.chaseAngle(current, target);
        assertTrue(chased > current);
        assertEquals(0, PlacementPresentations.directionFrame(0));
        assertEquals(4, PlacementPresentations.directionFrame(Math.PI / 2));
        assertEquals(8, PlacementPresentations.directionFrame(Math.PI));
        assertEquals(12, PlacementPresentations.directionFrame(3 * Math.PI / 2));
    }
}
