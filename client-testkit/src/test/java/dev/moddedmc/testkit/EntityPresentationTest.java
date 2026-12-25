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
