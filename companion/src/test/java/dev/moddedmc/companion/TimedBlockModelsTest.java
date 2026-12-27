package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class TimedBlockModelsTest {
    private static final String PROFILE = """
            {"model":"fixture:timed","incarnation":"37","remaining":120,"lifetime":200,
             "amplitude":10,"frequency":0.2,"cloud":true}
            """;

    private static TimedBlockModels.Spec spec(String raw) {
        return TimedBlockModels.decode(JsonParser.parseString("{\"timed_model\":" + raw + "}").getAsJsonObject());
    }

    private static TimedBlockModels.Spec field(String key, String raw) {
        var profile = JsonParser.parseString(PROFILE).getAsJsonObject();
        profile.add(key, JsonParser.parseString(raw));
        return spec(profile.toString());
    }

    @Test void keepsTypedProducerBoundsOptionalCloudAndScale() {
        var value = spec(PROFILE);
        assertNotNull(value);
        assertEquals("fixture:timed", value.model().toString());
        assertEquals("minecraft:timed", field("model", "\"timed\"").model().toString());
        assertEquals("37", value.incarnation());
        assertEquals(120, value.remaining());
        assertEquals(200, value.lifetime());
        assertEquals(10f, value.amplitude());
        assertEquals(0.2f, value.frequency());
        assertTrue(value.cloud());
        assertEquals((120 - 0.25f - 10 * (float)Math.sin((20 + 0.25f) * 0.2f)) / 200,
                value.scale(20, 0.25f), 0.000001f);
        assertEquals(120, field("remaining", "120.0").remaining());
        assertEquals(200, field("lifetime", "200.0").lifetime());
        var minimum = spec("""
                {"model":"fixture:timed","incarnation":"x","remaining":0,"lifetime":1,
                 "amplitude":0.5,"frequency":2}
                """);
        assertNotNull(minimum);
        assertEquals(0, minimum.remaining());
        assertEquals(1, minimum.lifetime());
        assertEquals(0.5f, minimum.amplitude());
        assertEquals(2f, minimum.frequency());
        assertFalse(minimum.cloud());
        assertFalse(field("cloud", "false").cloud());
        var maximum = spec("""
                {"model":"fixture:timed","incarnation":"x","remaining":12000,"lifetime":12000,
                 "amplitude":6000,"frequency":0}
                """);
        assertNotNull(maximum);
        assertEquals(12000, maximum.lifetime());
        assertEquals(12000, maximum.remaining());
    }

    @Test void rejectsFractionalWrappedAndWrongTypeTickCounts() {
        for (String invalid : new String[]{"-1", "201", "120.5", "4294967416", "1e100",
                "\"120\"", "true", "null", "[]", "{}"}) {
            assertNull(field("remaining", invalid), invalid);
        }
        for (String invalid : new String[]{"0", "12001", "200.5", "4294967496", "1e100",
                "\"200\"", "true", "null", "[]", "{}"}) {
            assertNull(field("lifetime", invalid), invalid);
        }
    }

    @Test void rejectsMalformedRequiredPrimitivesAndPreRoundBounds() {
        for (String invalid : new String[]{"1", "true", "null", "[]", "{}", "\"\"", "\"fixture:\"", "\"fixture:INVALID\""}) {
            assertNull(field("model", invalid), invalid);
        }
        for (String invalid : new String[]{"1", "true", "null", "[]", "{}", "\"\"",
                "\"123456789012345678901234567890123\""}) {
            assertNull(field("incarnation", invalid), invalid);
        }
        for (String invalid : new String[]{"-1", "-1e-100", "100.00000001", "1e100",
                "\"10\"", "\"NaN\"", "true", "null", "[]", "{}"}) {
            assertNull(field("amplitude", invalid), invalid);
        }
        for (String invalid : new String[]{"-1", "-1e-100", "2.0000000001", "1e100",
                "\"0.2\"", "\"Infinity\"", "true", "null", "[]", "{}"}) {
            assertNull(field("frequency", invalid), invalid);
        }
        for (String invalid : new String[]{"\"true\"", "\"false\"", "1", "0", "null", "[]", "{}"}) {
            assertNull(field("cloud", invalid), invalid);
        }
        for (String invalid : new String[]{"null", "[]", "{}", "1", "\"bad\""}) {
            assertNull(spec(invalid), invalid);
        }
        assertNull(TimedBlockModels.decode(null));
        assertNull(TimedBlockModels.decode(JsonParser.parseString("{\"crop_age\":2}").getAsJsonObject()));
    }
}
