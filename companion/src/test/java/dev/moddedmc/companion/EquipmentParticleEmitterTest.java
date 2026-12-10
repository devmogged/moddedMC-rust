package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class EquipmentParticleEmitterTest {
    private static final String CATALOG = """
            {"head_particles":{"example:mask":[{"particle":"example:puff",
              "offsets":[[0.25,-0.3,0.25],[-0.25,-0.3,0.25]],
              "frequency":0.05,"minimum_cosine":0.9,"chance":0.5,"velocity_spread":0.05}]}}
            """;

    @Test
    void gatesEachBreathAndRotatesBothEyeOffsets() {
        var profile = EquipmentParticleEmitter.read(JsonParser.parseString(CATALOG).getAsJsonObject())
                .get(Identifier.parse("example:mask")).getFirst();
        assertTrue(profile.active(0));
        assertTrue(profile.active(9));
        assertFalse(profile.active(10));
        assertFalse(profile.active(63));
        assertTrue(profile.active(126));
        var eye = new Vec3(10, 20, 30);
        var right = profile.offsets().getFirst();
        var left = profile.offsets().getLast();
        assertEquals(eye.add(.25, (float)-.3, .25), EquipmentParticleEmitter.origin(eye, right, 0, 0));
        var rotated = EquipmentParticleEmitter.origin(eye, right, 0, 90);
        assertEquals(9.75, rotated.x, 1e-6);
        assertEquals(19.7, rotated.y, 1e-6);
        assertEquals(30.25, rotated.z, 1e-6);
        var pitched = EquipmentParticleEmitter.origin(eye, left, 90, 0);
        assertEquals(9.75, pitched.x, 1e-6);
        assertEquals(19.75, pitched.y, 1e-6);
        assertEquals(29.7, pitched.z, 1e-6);
    }

    @Test
    void rejectsUnboundedEmitter() {
        assertThrows(IllegalArgumentException.class, () -> EquipmentParticleEmitter.read(
                JsonParser.parseString(CATALOG.replace("0.05}]", "20}]")).getAsJsonObject()));
    }
}
