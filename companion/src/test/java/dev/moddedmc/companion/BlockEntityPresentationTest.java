package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class BlockEntityPresentationTest {
    private static final String VALID = """
            {"version":1,"x":-17,"y":64,"z":32,"kind":"example:station",
             "snapshot":{"item_model":"example:station/tool","progress":3}}
            """;

    @Test
    void stationPhasesAreExplicitAndClearDoesNotSpawnDecorations() {
        String station = VALID.replace("example:station\"", "easy_villagers:iron_farm\"");
        var golem = decode(station.replace("\"progress\":3", "\"golem\":true"));
        assertEquals("iron_farm", golem.station());
        assertTrue(golem.golem());
        assertFalse(golem.curing());
        var clear = decode(station.replace("{\"item_model\":\"example:station/tool\",\"progress\":3}", "null"));
        assertEquals("", clear.station());
        assertFalse(clear.golem());
    }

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
    void decodesSignAppearanceWithoutAnItemDisplay() {
        var snapshot = """
                {"version":1,"x":1,"y":2,"z":3,"kind":"example:sign",
                 "snapshot":{"sign":{"sprite":"example:block/canvas","editor":"example:textures/gui/canvas.png",
                                      "text_brightness":0.6}}}
                """;
        var state = decode(snapshot);
        assertNotNull(state);
        assertNull(state.itemModel());
        assertEquals("example:block/canvas", state.sign().sprite().toString());
        assertEquals("example:textures/gui/canvas.png", state.sign().editor().toString());
        assertEquals(0.6f, state.sign().textBrightness());
        assertNull(decode(snapshot.replace("0.6", "1.5")).sign());
    }

    @Test
    void decodesPrivateBrushProgressWithoutOverwritingClaimMarkers() {
        var status = """
                {"version":1,"x":1,"y":2,"z":3,"kind":"lootr:suspicious_sand",
                 "snapshot":{"claim_marker":"claimed","refresh":true}}
                """;
        assertTrue(decode(status).marker().claimed());
        assertTrue(decode(status).marker().refresh());
        assertNull(decode(status).brush());

        var preview = """
                {"version":1,"x":1,"y":2,"z":3,"kind":"lootr:suspicious_sand","transient":true,
                 "snapshot":{"brush_hits":6,"brush_face":3,"brush_item":"0a000000"}}
                """;
        var brush = decode(preview).brush();
        assertEquals(6, brush.hits());
        assertEquals(net.minecraft.core.Direction.SOUTH, brush.face());
        assertNull(decode(preview).marker());
        assertNull(decode(preview.replace("suspicious_sand", "chest")));
        assertNull(decode(preview.replace("brush_hits\":6", "brush_hits\":10")));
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
