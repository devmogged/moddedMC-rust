package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

/** Numerical profile checks on the shipped Farmer's Delight definition, not a rendered client. */
class RisingSmokeTest {
    private static JsonObject steam() throws IOException {
        // The ordinary companion tests run in the companion Gradle project.
        var file = Path.of("..", "mods", "farmersdelight", "resources", "assets",
                "farmersdelight", "moddedmc", "particles.json");
        return JsonParser.parseString(Files.readString(file)).getAsJsonObject().getAsJsonObject("steam");
    }

    @Test
    void fadeUsesTheNominalRandomLifetimeAndFixedFloatDecrements() throws IOException {
        var profile = steam();
        int minimum = profile.get("lifetime").getAsInt();
        var smoke = CustomParticles.RisingSmoke.read(profile.getAsJsonObject("rising_smoke"));
        var fixed = smoke.drift();
        assertNotNull(fixed);
        assertTrue(smoke.valid(minimum));
        assertEquals(80, minimum);
        assertEquals(50, smoke.lifetimeVariation());
        assertTrue(smoke.randomSprite());
        assertEquals(.25f, fixed.collisionSize());

        // Source: Farmer's Delight 1.21.1-1.3.4, SteamParticle.tick.
        // Test every possible lifetime, rather than rounding fractions at a typical age.
        for (int life = 80; life <= 129; life++) {
            assertEquals(life, smoke.totalLifetime(life));
            float opacity = smoke.initialAlpha(life);
            assertEquals(.6f, opacity);
            int decrements = 0;
            for (int age = 0; age < life; age++) {
                assertTrue(fixed.active(age, life, opacity));
                float next = fixed.nextAlpha(age + 1, life, opacity);
                if (next != opacity) decrements++;
                if (age + 1 < life - 60) assertEquals(.6f, next);
                if (age + 1 == life - 60) assertEquals(.6f - .02f, next);
                if (age + 1 >= life - 31) assertEquals(0x1.0p-25f, next);
                opacity = next;
            }
            assertEquals(30, decrements);
            assertFalse(fixed.active(life, life, opacity));
        }
        assertFalse(fixed.active(1, 80, 0));
        assertFalse(fixed.active(1, 80, -.01f));
        assertEquals(.01f, fixed.nextAlpha(80, 80, .01f));
    }

    @Test
    void lateralSamplesAndLaunchRiseUseIndependentFloatDivisionsBeforeMovement() throws IOException {
        var fixed = CustomParticles.RisingSmoke.read(steam().getAsJsonObject("rising_smoke")).drift();
        for (float sample : new float[]{0, .25f, .75f, Math.nextDown(1f)}) {
            assertEquals((double) (sample / 5000.0f), fixed.lateral(sample, true));
            assertEquals((double) (sample / 5000.0f * -1.0f), fixed.lateral(sample, false));
            assertEquals((double) (sample / 500.0f), fixed.launchRise(sample));
        }
        // Two independent axes and two successive samples are cumulative;
        // no shared random sign, post-movement friction or vertical cap is applied.
        double x = .0001, z = -.0002;
        x += fixed.lateral(.25f, true);
        z += fixed.lateral(.75f, false);
        x += fixed.lateral(.5f, false);
        z += fixed.lateral(.125f, true);
        assertEquals(.0001 + (double)(.25f / 5000f) - (double)(.5f / 5000f), x);
        assertEquals(-.0002 - (double)(.75f / 5000f) + (double)(.125f / 5000f), z);
        double launch = .015 + fixed.launchRise(.75f);
        double first = fixed.beforeMoveRise(launch);
        assertEquals(.015 + (double)(.75f / 500f) - (double)3.0E-6f, first);
        assertEquals(first - (double)3.0E-6f, fixed.beforeMoveRise(first));
        assertEquals(.02 - (double)3.0E-6f, fixed.beforeMoveRise(.02));
    }

    @Test
    void missingOptionRetainsExistingFractionalSmokeAndMalformedOptionsRefuse() throws IOException {
        var motion = steam().getAsJsonObject("rising_smoke");
        var legacy = motion.deepCopy();
        legacy.remove("tick_drift");
        var smoke = CustomParticles.RisingSmoke.read(legacy);
        assertNull(smoke.drift());
        assertTrue(smoke.valid(80));
        assertEquals(58, smoke.totalLifetime(80));
        assertEquals(93, smoke.totalLifetime(129));
        assertEquals(.6f, smoke.initialAlpha(80));
        assertEquals(.6f, smoke.alphaAt(34, 80));
        assertTrue(smoke.alphaAt(35, 80) > 0 && smoke.alphaAt(35, 80) < .6f);
        assertEquals(0f, smoke.alphaAt(58, 80));
        assertEquals(.001, smoke.verticalBoost());
        assertEquals(.017, smoke.nextRise(.05));
        var oldStack = new CustomParticles.RisingSmoke(40, .8f, 1, 1, 1.002f, 0, .99f, 0, .03);
        assertTrue(oldStack.valid(125));
        assertEquals(.5f, oldStack.alphaAt(135, 150), 1e-6f);
        assertEquals(.03, oldStack.nextRise(.05));

        for (String[] invalid : new String[][]{
                {"fade_before_end_ticks", "0"}, {"fade_before_end_ticks", "81"},
                {"alpha_step", "0"}, {"alpha_step", "1.01"}, {"alpha_floor", "-0.01"},
                {"horizontal_jitter_divisor", "0"}, {"horizontal_jitter_divisor", "1e99"},
                {"launch_rise_divisor", "0.5"}, {"gravity", "-0.000001"}, {"gravity", "1.01"},
                {"collision_size", "0"}, {"collision_size", "1.01"}
        }) {
            var changed = motion.deepCopy();
            changed.getAsJsonObject("tick_drift").add(invalid[0], JsonParser.parseString(invalid[1]));
            assertFalse(CustomParticles.RisingSmoke.read(changed).valid(80), invalid[0] + "=" + invalid[1]);
        }
        var fractional = motion.deepCopy();
        fractional.getAsJsonObject("tick_drift").addProperty("fade_before_end_ticks", 59.5);
        assertThrows(ArithmeticException.class, () -> CustomParticles.RisingSmoke.read(fractional));
        var conflictingFade = motion.deepCopy();
        conflictingFade.addProperty("fade_in_progress", .22);
        assertFalse(CustomParticles.RisingSmoke.read(conflictingFade).valid(80));
        var tooLong = motion.deepCopy();
        tooLong.addProperty("lifetime_variation", 1200);
        assertFalse(CustomParticles.RisingSmoke.read(tooLong).valid(80));
    }
}
