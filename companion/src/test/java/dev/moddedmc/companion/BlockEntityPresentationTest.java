package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class BlockEntityPresentationTest {
    private static final String VALID = """
            {"version":1,"x":-17,"y":64,"z":32,"kind":"example:station",
             "snapshot":{"item_model":"example:station/tool","progress":3}}
            """;

    private static BlockEntityPresentation.State decode(String json) {
        return BlockEntityPresentation.decode(json.getBytes(StandardCharsets.UTF_8));
    }

    @Test
    void decodesItemModelSnapshotAndClear() {
        var state = decode(VALID);
        assertNotNull(state);
        assertEquals(-17, state.pos().getX());
        assertEquals(64, state.pos().getY());
        assertEquals(32, state.pos().getZ());
        assertEquals("example:station", state.kind().toString());
        assertEquals("example:station/tool", state.itemModel().toString());
        var clear = decode(VALID.replace("{\"item_model\":\"example:station/tool\",\"progress\":3}", "null"));
        assertNotNull(clear);
        assertEquals(state.pos(), clear.pos());
        assertNull(clear.itemModel());
        assertNull(decode(VALID.replace("\"item_model\"", "\"unknown\"")).itemModel());
    }

    @Test
    void decodesBoundedResidentAppearance() {
        var resident = """
                {"type":"minecraft:plains","profession":"minecraft:librarian",
                 "baby":true,"zombified":false}
                """;
        var data = VALID.replace("\"progress\":3", "\"residents\":[" + resident + "]");
        var appearance = decode(data).residents().getFirst();
        assertEquals("minecraft:librarian", appearance.profession().toString());
        assertTrue(appearance.baby());
        assertFalse(appearance.zombified());
        assertNull(decode(VALID.replace("\"progress\":3",
                "\"residents\":[" + resident + "," + resident + "," + resident + "]")));
    }

    @Test
    void readsCropAgeOnlyWhenPresent() {
        assertNull(decode(VALID).cropAge());
        assertEquals(3, decode(VALID.replace("progress", "crop_age")).cropAge());
        assertNull(decode(VALID.replace("\"progress\":3", "\"crop_age\":-1")));
    }

    @Test
    void rejectsMalformedEnvelopes() {
        assertNull(decode(VALID.replace("\"version\":1", "\"version\":2")));
        assertNull(decode(VALID.replace("\"x\":-17", "\"x\":-17.5")));
        assertNull(decode(VALID.replace("\"y\":64", "\"y\":2147483648")));
        assertNull(decode(VALID.replace("example:station\"", "INVALID\"")));
        assertNull(decode(VALID.replace("{\"item_model\":\"example:station/tool\",\"progress\":3}", "[]")));
        assertNull(decode("{}"));
        assertNull(decode("x".repeat(8193)));
    }
}
