package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MobPresentationTest {
    private static final String VALID = """
            {"version":1,"entity":42,"uuid":"12345678-1234-1234-1234-123456789abc",
             "kind":"alexsmobs:rattlesnake","pose":"rattle","variant":"adult","age":20}
            """;

    private static MobPresentation.State decode(String json) {
        return MobPresentation.decode(json.getBytes(StandardCharsets.UTF_8));
    }

    @Test
    void decodesBoundedPublicState() {
        var state = decode(VALID);
        assertNotNull(state);
        assertEquals(42, state.entity());
        assertEquals("alexsmobs:rattlesnake", state.kind().toString());
        assertEquals("rattle", state.pose());
        assertEquals("adult", state.variant());
        assertEquals("", state.overlay());
        assertEquals("spots", decode(VALID.replace("\"age\":20", "\"overlay\":\"spots\",\"age\":20")).overlay());
        assertEquals(20, state.age());
    }

    @Test
    void rejectsInvalidPayloads() {
        assertNull(decode(VALID.replace("\"version\":1", "\"version\":2")));
        assertNull(decode(VALID.replace("\"entity\":42", "\"entity\":-1")));
        assertNull(decode(VALID.replace("\"rattle\"", "\"bad/pose\"")));
        assertNull(decode(VALID.replace("\"age\":20", "\"overlay\":\"bad/layer\",\"age\":20")));
        assertNull(decode(VALID.replace("\"age\":20", "\"age\":-1")));
        assertNull(decode(VALID.replace("\"adult\"", "\"" + "x".repeat(65) + "\"")));
        assertNull(decode("x".repeat(1025)));
        assertNull(decode("{}"));
    }
}
