package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.file.Files;
import java.nio.file.Path;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class RangeBoardTest {
    private static final String STATE = """
        {"title":"Stress multiplier (%)","action":"create:value_settings/1/board",
        "target":[4,64,7],"face":1,"row_labels":["%"],"min":0,"max":800,
        "step":8,"row":0,"value":100,"milestone":100,"suffix":"%",
        "signed":false,"nonzero":true}
        """;

    @Test
    void releaseQuantizationAndMilestoneSelection() {
        var board = RangeBoard.parse(JsonParser.parseString(STATE).getAsJsonObject());
        assertNotNull(board);
        assertEquals(100, board.last());
        assertEquals(12, board.initial());
        assertEquals(96, board.at(board.initial()));
        assertEquals("8%", board.format(0, 0));
        assertEquals("112%", board.format(0, board.advance(12, 2, false)));
        assertEquals(100, board.advance(12, 1, true));
        assertEquals(0, board.advance(12, -1, true));
        double start = board.coordinate(0), end = board.coordinate(board.last());
        for (int i = 0; i <= board.last(); i++)
            assertEquals(i, board.nearest((board.coordinate(i) - start) / (end - start), false));
        assertEquals(0, board.nearest(-1, false));
        assertEquals(100, board.nearest(2, false));
        assertEquals(0, board.nearest(.25, true));
        assertEquals(100, board.nearest(.75, true));
    }

    @Test
    void signedAndPartialRangeAndMalformedState() {
        var signed = STATE.replace("[\"%\"]", "[\"\\u27f3\",\"\\u27f2\"]")
                .replace("\"signed\":false", "\"signed\":true")
                .replace("\"value\":100", "\"value\":800")
                .replace("\"max\":800", "\"max\":801")
                .replace("\"value\":800", "\"value\":801");
        var board = RangeBoard.parse(JsonParser.parseString(signed).getAsJsonObject());
        assertNotNull(board);
        assertEquals(101, board.last());
        assertEquals(101, board.initial());
        assertEquals(801, board.at(101));
        assertEquals("8 \u27f3", board.format(0, 0));
        assertEquals("801 \u27f2", board.format(1, 101));
        for (String invalid : new String[]{
                STATE.replace("\"step\":8", "\"step\":0"),
                STATE.replace("\"face\":1", "\"face\":6"),
                STATE.replace("\"row\":0", "\"row\":1"),
                STATE.replace("\"milestone\":100", "\"milestone\":0"),
                STATE.replace("\"max\":800", "\"max\":200000")})
            assertNull(RangeBoard.parse(JsonParser.parseString(invalid).getAsJsonObject()));
    }

    @Test
    void packDeclaresAllReleasedAtlasSegments() throws Exception {
        String catalog = Files.readString(Path.of("../mods/create/resources/assets/create/moddedmc/screens.json"));
        var layout = StandaloneLayout.parse(catalog, "value_board");
        assertNotNull(layout);
        assertTrue(layout.rangeBoard());
        assertEquals(80, layout.atlases().get("outer").u());
        assertEquals(7, layout.atlases().get("milestone").width());
        assertNull(StandaloneLayout.parse(catalog.replace("\"frame_top\"", "\"missing_top\""), "value_board"));
    }
}
