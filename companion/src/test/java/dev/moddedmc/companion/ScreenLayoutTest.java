package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ScreenLayoutTest {
    @Test
    void exactMaximumRemainsSelectableOnAFullIntegerRangeBoard() {
        var state = com.google.gson.JsonParser.parseString("""
            {"title":"Settings","action":"create:board/1","target":[1,2,3],"face":1,
             "row_labels":["Value"],"option_labels":[],"row":0,"min":0,"max":2147483647,
             "step":1,"value":2147483646,"milestone":10,"signed":false,"suffix":"","nonzero":false}
            """).getAsJsonObject();
        var board = RangeBoard.parse(state);
        assertNotNull(board);
        assertEquals(Integer.MAX_VALUE - 1, board.initial());
        assertEquals(Integer.MAX_VALUE, board.nearest(1.0, false));
        assertEquals(Integer.MAX_VALUE, board.nearest(1.0, true));
        assertEquals(Integer.MAX_VALUE, board.advance(board.initial(), 1, false));
        assertEquals(Integer.MAX_VALUE - 1, board.at(Integer.MAX_VALUE - 1));
        assertTrue(board.coordinate(Integer.MAX_VALUE) > board.coordinate(Integer.MAX_VALUE - 1));
        var projected = new java.util.concurrent.atomic.AtomicInteger();
        long next = board.nextVisibleMilestone(0, 5, i -> {
            projected.incrementAndGet();
            return (int)(i * 200L / Integer.MAX_VALUE);
        });
        assertTrue(next > 50_000L);
        assertTrue(projected.get() <= 32);

        state.addProperty("min", -1);
        assertNull(RangeBoard.parse(state));
    }

    private static ScreenLayout hint(String value) {
        return ScreenLayout.parse("""
            {"demo":{"version":1,"title":"Demo","width":176,"height":166,
              "texture":"textures/gui/demo.png","textureWidth":256,"textureHeight":256,
              "containerSlots":9,"stateSlot":0,"slots":[{"index":4,"x":80,"y":35,"emptyHint":"%s"}],
              "inventory":{"x":8,"y":84,"hotbarY":142},"layers":[],"buttons":[],"labels":[]}}
            """.formatted(value), "demo");
    }

    @Test
    void rejectsBlankAndOversizedSlotHints() {
        var text = "x".repeat(256);
        assertEquals(text, hint(text).slots().getFirst().emptyHint());
        assertNull(hint(text + "x"));
        assertNull(hint("  "));
    }

    @Test
    void boundsNumberFieldAndBothStatesOfTexturedButtons() {
        var panel = """
            {"demo":{"version":1,"title":"Demo","width":176,"height":166,
              "texture":"textures/gui/demo.png","textureWidth":256,"textureHeight":256,
              "containerSlots":9,"stateSlot":0,"slots":[],"labels":[],"layers":[],
              "inventory":{"x":8,"y":84,"hotbarY":142},"titleStyle":{"hidden":true},
              "numberField":{"x":140,"y":26,"width":36,"height":16},
              "buttons":[{"slot":3,"x":6,"y":26,"width":16,"height":16,"label":"Mode",
                "u":176,"v":33,"hoverU":240,"hoverV":33,"pressedV":33,"textKey":"mode",
                "visibleWhen":"ready","icon":{"u":224,"v":240,"when":"active","activeU":240,"activeV":240}}]}}
            """;
        var layout = ScreenLayout.parse(panel, "demo");
        assertNotNull(layout);
        assertTrue(layout.titleStyle().hidden());
        assertEquals(36, layout.numberField().width());
        assertNull(ScreenLayout.parse(panel.replace("140", "141"), "demo"));
        assertNull(ScreenLayout.parse(panel.replace("hoverU\":240", "hoverU\":241"), "demo"));
        assertNull(ScreenLayout.parse(panel.replace("activeV\":240", "activeV\":241"), "demo"));
        assertNull(ScreenLayout.parse(panel.replace("ready", "bad key"), "demo"));
    }
}
