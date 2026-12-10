package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class EffectGlowProfileTest {
    private static final String PROFILE = """
            {"high_amplifier":3,"base":[0.15,0.65,0],"pulse":[0,0.15,0],
             "high_base":[0,0.85,0.85],"high_pulse":[0,0.15,0.15],
             "opacity_per_level":0.33,"high_opacity":0.9,"frequency":2000}
            """;

    @Test
    void releasedRadiationLevelsAndPulse() {
        var profile = EffectGlowProfile.read(JsonParser.parseString(PROFILE).getAsJsonObject());
        assertEquals(.33f, profile.opacity(0));
        assertEquals(.66f, profile.opacity(1));
        assertEquals(.99f, profile.opacity(2), 1e-6);
        assertEquals(.9f, profile.opacity(3));
        assertEquals(.9f, profile.opacity(255));
        assertColor(new Vec3(.15, .8, 0), profile.color(0, 0, 0));
        assertColor(new Vec3(0, 1, 1), profile.color(3, 24000, 0));
        float maximum = (float) (Math.PI * 12 / 2);
        assertColor(new Vec3(.15, .95, 0), profile.color(2, 18, maximum - 18));
        assertColor(new Vec3(0, 1.15, 1.15), profile.color(3, 18, maximum - 18));
        assertEquals(Math.round(.9f * 255), profile.maskColor(3, 18, maximum - 18) >>> 24);
    }

    @Test
    void rejectsInvalidRanges() {
        for (String invalid : new String[]{PROFILE.replace("0.15,0.65,0", "0.15,1.9,0"),
                PROFILE.replace("0.9,", "1.1,"), PROFILE.replace("high_amplifier\":3", "high_amplifier\":256")}) {
            assertThrows(IllegalArgumentException.class,
                    () -> EffectGlowProfile.read(JsonParser.parseString(invalid).getAsJsonObject()));
        }
    }

    private static void assertColor(Vec3 expected, Vec3 actual) {
        assertEquals(expected.x, actual.x, 1e-6);
        assertEquals(expected.y, actual.y, 1e-6);
        assertEquals(expected.z, actual.z, 1e-6);
    }
}
