package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class EntityPresentationTest {
    private static JsonObject json(String text) {
        return JsonParser.parseString(text).getAsJsonObject();
    }

    @Test void checksExactFieldsAndInclusiveNumericRangesWithoutAcceptingMissingFields() {
        var sample = json("""
            {"pose":"bite","elapsed_ticks":7.5,"keyframe_index":1,"layers":[],"animation":null}
            """);
        assertTrue(Testkit.matchesPresentation(sample, json("{\"pose\":\"bite\",\"layers\":[]}"),
            json("{\"elapsed_ticks\":[7.5,8]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"pose\":\"idle\"}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{}"), json("{\"elapsed_ticks\":[0,7]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{}"), json("{\"animation\":[0,1]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"absent\":null}"), json("{}")));
        assertTrue(Testkit.matchesPresentation(sample, json("{\"animation\":null}"), json("{}")));
    }

    @Test void observesExactClientHealthAndMaximumIndependentlyOfRenderingFields() {
        var sample = json("{\"custom\":true,\"texture\":\"demo:textures/example.png\",\"layers\":[]}");
        EntityPresentationProbe.recordClientHealth(sample, 47.5f, 190f);
        assertTrue(Testkit.matchesPresentation(sample,
            json("{\"client_health\":47.5,\"client_max_health\":190,\"custom\":true,\"layers\":[]}"),
            json("{\"client_health\":[47.5,47.5]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"client_health\":47}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"client_max_health\":100}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{}"), json("{\"client_health\":[48,94]}")));
        assertEquals("demo:textures/example.png", sample.get("texture").getAsString());

        var vanilla = json("{\"custom\":false}");
        EntityPresentationProbe.recordClientHealth(vanilla, 94f, 100f);
        assertTrue(Testkit.matchesPresentation(vanilla,
            json("{\"client_health\":94,\"client_max_health\":100,\"custom\":false}"), json("{}")));
        // If authoritative server NBT has changed to 42 while the client still
        // holds 94, a check of the observed client state must fail, not infer 42.
        assertFalse(Testkit.matchesPresentation(vanilla, json("{\"client_health\":42}"), json("{}")));

        var dead = new JsonObject();
        EntityPresentationProbe.recordClientHealth(dead, 0f, 190f);
        assertTrue(Testkit.matchesPresentation(dead, json("{\"client_health\":0,\"client_max_health\":190}"),
            json("{}")));
        // An observation without the optional fields does not match numeric
        // expectations. Never manufacture zero for an absent health sample.
        var noHealth = json("{\"custom\":false}");
        assertFalse(Testkit.matchesPresentation(noHealth, json("{\"client_health\":0}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(noHealth, json("{}"), json("{\"client_max_health\":[0,190]}")));
    }

    @Test void recordsSubmittedAnglesWithoutMistakingRelativeYawForAWorldHeading() {
        var sample = new JsonObject();
        EntityPresentationProbe.recordLivingRotation(sample, -180f, -15f, 7.5f);
        assertEquals(-180f, sample.get("render_body_yaw_deg").getAsFloat());
        assertEquals(180f, sample.get("render_body_from_south_deg").getAsFloat());
        assertEquals(-15f, sample.get("render_head_relative_yaw_deg").getAsFloat());
        assertEquals(7.5f, sample.get("render_head_pitch_deg").getAsFloat());
        for (float yaw : new float[] {0f, 360f, -360f}) {
            EntityPresentationProbe.recordLivingRotation(sample, yaw, 0, 0);
            assertEquals(0f, sample.get("render_body_from_south_deg").getAsFloat());
        }
        EntityPresentationProbe.recordLivingRotation(sample, 90f, 0, 0);
        assertEquals(90f, sample.get("render_body_from_south_deg").getAsFloat());
    }
}
