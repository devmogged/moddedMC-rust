package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class RisingSmokeTest {
    private static JsonObject steam() {
        return JsonParser.parseString("""
                {"lifetime_variation":50,"fade_start_progress":0.43,"fade_end_progress":0.72,
                 "alpha":0.6,"growth":1,"roll_speed":0,"horizontal_friction":1,
                 "rise_acceleration":-0.000003,"rise_limit":0.017,"vertical_boost":0.001,"random_sprite":true,
                 "tick_drift":{"horizontal_jitter":0.0002,"rise_jitter":0.001,
                    "fade_before_end_ticks":60,"fade_duration_ticks":30,"collision_size":0.25}}
                """).getAsJsonObject();
    }

    @Test void fixedWindowFollowsEachSampledLifetimeIncludingTheFirstSubtraction() {
        var profile = CustomParticles.RisingSmoke.read(steam());
        assertTrue(profile.valid(80));
        for (int span = 80; span < 130; span++) {
            assertEquals(span, profile.totalLifetime(span));
            float alpha = .6f;
            for (int age = 0; age <= span; age++) {
                if (age >= span - 60 && alpha > .01f) alpha -= .02f;
                assertEquals(alpha, profile.alphaAt(age, span), 1e-6f);
            }
        }
    }

    @Test void signedDriftAndLaunchJitterAreIndependentOfTheFade() {
        var profile = CustomParticles.RisingSmoke.read(steam());
        var drift = profile.drift();
        assertEquals(.25f, drift.collisionSize());
        assertEquals(.00015, drift.sideways(.75f, true), 1e-10);
        assertEquals(-.00005, drift.sideways(.25f, false), 1e-10);
        assertEquals(0, profile.verticalBoost() + drift.rise(0), 1e-10);
        assertEquals(.0015, profile.verticalBoost() + drift.rise(.75f), 1e-10);
        assertEquals(.016497, profile.nextRise(.015 + profile.verticalBoost() + drift.rise(.75f)), 1e-10);
        assertTrue(profile.randomSprite());
    }

    @Test void legacyProfilesKeepProportionalFadingAndVelocity() {
        var motion = steam();
        motion.remove("tick_drift");
        var old = CustomParticles.RisingSmoke.read(motion);
        assertNull(old.drift());
        assertEquals(58, old.totalLifetime(80));
        assertEquals(.6f, old.alphaAt(34, 80));
        assertTrue(old.alphaAt(35, 80) < .6f);
        var stack = new CustomParticles.RisingSmoke(40, .8f, 1, 1, 1.002f, 0, .99f, 0, .03);
        assertTrue(stack.valid(125));
        assertEquals(.5f, stack.alphaAt(135, 150), 1e-6f);
        assertEquals(.03, stack.nextRise(.05), 1e-10);
        motion.addProperty("fade_in_progress", .22);
        motion.addProperty("vertical_friction", .86);
        var fadeIn = CustomParticles.RisingSmoke.read(motion);
        assertEquals(.3f, fadeIn.alphaAt(11, 100), 1e-6f);
        assertEquals(.008597, fadeIn.nextRise(.01), 1e-10);
    }

    @Test void invalidTickWindowsAndUnboundedDriftAreRejected() {
        for (var key : new String[] {"horizontal_jitter", "rise_jitter", "collision_size",
                "fade_duration_ticks", "fade_before_end_ticks"}) {
            var motion = steam();
            motion.getAsJsonObject("tick_drift").addProperty(key, -1);
            assertFalse(CustomParticles.RisingSmoke.read(motion).valid(80));
        }
        var motion = steam();
        var drift = motion.getAsJsonObject("tick_drift");
        drift.addProperty("fade_duration_ticks", 61);
        assertFalse(CustomParticles.RisingSmoke.read(motion).valid(80));
        drift.addProperty("fade_duration_ticks", 0);
        assertFalse(CustomParticles.RisingSmoke.read(motion).valid(80));
        drift.addProperty("fade_duration_ticks", 30.5);
        assertThrows(ArithmeticException.class, () -> CustomParticles.RisingSmoke.read(motion));
        assertFalse(CustomParticles.RisingSmoke.read(steam()).valid(60));
    }
}
