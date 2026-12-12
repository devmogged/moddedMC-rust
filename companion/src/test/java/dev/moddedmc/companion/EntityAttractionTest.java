package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.minecraft.util.RandomSource;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class EntityAttractionTest {
    private static final String MOTION = """
        {"lifetime_variation":30,"velocity_jitter":0.4,"launch_speed":0.06,"launch_rise":0.1,
         "size_multiplier_min":1.2,"size_multiplier_max":1.7,"grow_rate":16,
         "color_min":[0.17,0.18,0.27],"color_max":[0.22,0.23,0.32],
         "alpha_min":0.5,"alpha_max":0.8,"target":"eye","attraction":0.05,
         "replace_velocity":[true,false,false],"drag":0.8,"collision":true}
        """;

    @Test void launchGrowthAndPredictedEyeMotionFollowProfile() {
        var motion = EntityAttraction.parse(JsonParser.parseString(MOTION).getAsJsonObject(), 40, .1f, .2f);
        var stepped = motion.steer(new Vec3(.2,.3,.4), Vec3.ZERO, new Vec3(1,0,0), new Vec3(0,1,0));
        assertEquals(.05 / Math.sqrt(2), stepped.x, 1e-7);
        assertEquals(.3 + .05 / Math.sqrt(2), stepped.y, 1e-7);
        assertEquals(.4, stepped.z, 1e-7);
        assertEquals(0, motion.growth(0, 40));
        assertEquals(.5f, motion.growth(1.25f, 40));
        assertEquals(1, motion.growth(40, 40));
        assertEquals(30, motion.lifetimeVariation());
        assertTrue(motion.collision());
        var random = RandomSource.create(123);
        for (int i = 0; i < 100; i++) {
            double speed = motion.launch(random).subtract(0, .1, 0).length();
            assertTrue(speed >= .06 - 1e-7 && speed <= .18 + 1e-7);
        }
    }

    @Test void rejectsInvalidAndConflictingParameters() {
        var json = JsonParser.parseString(MOTION).getAsJsonObject();
        json.addProperty("lifetime_variation", 1200);
        assertThrows(IllegalArgumentException.class, () -> EntityAttraction.parse(json, 40, .1f, .2f));
        json.addProperty("lifetime_variation", 30);
        json.addProperty("target", "unknown");
        assertThrows(IllegalArgumentException.class, () -> EntityAttraction.parse(json, 40, .1f, .2f));
        json.addProperty("target", "eye");
        json.addProperty("drag", 1.1);
        assertThrows(IllegalArgumentException.class, () -> EntityAttraction.parse(json, 40, .1f, .2f));
    }
}
