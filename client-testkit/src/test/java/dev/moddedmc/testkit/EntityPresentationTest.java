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
}
