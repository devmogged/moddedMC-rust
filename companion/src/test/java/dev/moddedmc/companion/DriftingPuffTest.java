package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.minecraft.util.RandomSource;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class DriftingPuffTest {
    private static final String PROFILE = """
            {"lifetime_floor":0.2,"velocity_jitter":0.4,"launch_speed":0.06,
             "launch_rise":0.1,"velocity_scale":0.125,"rise_min":0.0008,"rise_max":0.002,
             "drag":0.96,"size_jitter":0.25,"grow_rate":32,"color_min":[0,0.5,0],
             "color_max":[0.25,1,0.25],"blue_from":"red","block_light":15}
            """;

    @Test
    void usesReleasedLifetimeAndGrowthDistributions() {
        var puff = DriftingPuff.read(JsonParser.parseString(PROFILE).getAsJsonObject(), 30);
        assertEquals(150, puff.lifetime(30, 0));
        assertEquals(30, puff.lifetime(30, 1));
        assertEquals((int) (30 / (.2 + .8 * .5)), puff.lifetime(30, .5f));
        assertEquals(.0008, puff.rise(0), 1e-8);
        assertEquals(.002, puff.rise(1), 1e-8);
        assertEquals(0f, puff.scale(0, 64));
        assertEquals(.5, puff.scale(1, 64), 1e-6);
        assertEquals(1f, puff.scale(2, 64));
        var random = RandomSource.create(2083);
        for (int i = 0; i < 128; i++) {
            var color = puff.color(random);
            assertEquals(color.x, color.z);
            assertTrue(color.x >= 0 && color.x <= .25 && color.y >= .5 && color.y <= 1);
            float size = puff.size(.1f, .2f, random);
            assertTrue(size >= .075f && size <= .25f);
            var motion = puff.velocity(new Vec3(.05, -.05, .02), random);
            assertTrue(motion.subtract(0, .0125, 0).length() >= .0075 - 1e-8);
            assertTrue(motion.subtract(0, .0125, 0).length() <= .0225 + 1e-8);
        }
    }

    @Test
    void rejectsOversizedLifetime() {
        assertThrows(IllegalArgumentException.class, () -> DriftingPuff.read(
                JsonParser.parseString(PROFILE.replace("0.2,", "0.01,")).getAsJsonObject(), 30));
    }
}
