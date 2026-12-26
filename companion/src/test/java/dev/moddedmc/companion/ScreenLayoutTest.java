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

    @Test
    void standaloneFormsKeepTheLegacyChoiceAndValidateIndependentChoices() {
        var panel = """
            {"edit":{"version":2,"title":"Placement","width":180,"height":90,
              "texture":"textures/gui/demo.png","textureWidth":256,"textureHeight":256,
              "tabs":[],"lists":[],"labels":[],"layers":[],
              "atlases":{"confirm":{"texture":"textures/gui/demo.png","width":16,"height":16}},
              "controls":[{"atlas":"confirm","x":160,"y":70,"label":"Confirm","action":"apply"}],
              "form":{"action":"apply","applyOnClose":true,
                "fields":[{"name":"x","label":"X","x":5,"y":5,"width":34,"height":12,"maxLength":11}],
                "choices":[
                  {"name":"rotation","label":"Rotation","x":5,"y":30,"width":70,"height":16,
                   "options":["None","90","180","270"]},
                  {"name":"mirror","label":"Mirror","x":80,"y":30,"width":70,"height":16,
                   "options":["None","Left-Right","Front-Back"]}]}}}
            """;
        var layout = StandaloneLayout.parse(panel, "edit");
        assertNotNull(layout);
        assertTrue(layout.form().applyOnClose());
        assertEquals(java.util.List.of("rotation", "mirror"),
                layout.form().choices().stream().map(StandaloneLayout.Choice::name).toList());
        assertNull(StandaloneLayout.parse(panel.replace("\"name\":\"mirror\"", "\"name\":\"rotation\""), "edit"));
        var legacy = com.google.gson.JsonParser.parseString(panel).getAsJsonObject();
        var form = legacy.getAsJsonObject("edit").getAsJsonObject("form");
        form.add("choice", form.remove("choices").getAsJsonArray().get(0));
        var older = StandaloneLayout.parse(legacy.toString(), "edit");
        assertNotNull(older);
        assertEquals("rotation", older.form().choices().getFirst().name());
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
    void fluidGaugeKeepsOnlyItsRealStateSlotAndRejectsOverlappingControls() {
        var panel = """
            {"tank":{"version":1,"title":"Tank","width":214,"height":204,
              "containerSlots":18,"stateSlot":16,"layers":[],"buttons":[],"labels":[],
              "slots":[{"index":12,"x":53,"y":58},{"index":16,"x":29,"y":55},
                       {"index":17,"x":197,"y":4}],
              "inventory":{"x":29,"y":122,"hotbarY":180},
              "plainPanel":{"x":21,"y":0,"width":176,"height":204},
              "fluidGauge":{"slot":16,"x":28,"y":17,"height":90}}}
            """;
        var layout = ScreenLayout.parse(panel, "tank");
        assertNotNull(layout);
        var gauge = layout.fluidGauge();
        assertTrue(gauge.contains(28, 17));
        assertTrue(gauge.contains(45.99, 106.99));
        assertFalse(gauge.contains(46, 17));
        assertFalse(gauge.contains(28, 107));
        assertNull(ScreenLayout.parse(panel.replace("\"slot\":16", "\"slot\":15"), "tank"));
        assertNull(ScreenLayout.parse(panel.replace("\"x\":53", "\"x\":40"), "tank"));
        assertNull(ScreenLayout.parse(panel.replace("\"x\":29,\"y\":55", "\"x\":30,\"y\":100"), "tank"));
        assertNull(ScreenLayout.parse(panel.replace("{\"index\":16,\"x\":29,\"y\":55},", ""), "tank"));
        assertNull(ScreenLayout.parse(panel.replace("\"height\":90", "\"height\":108"), "tank"));
        assertNull(ScreenLayout.parse(panel.replace("\"fluidGauge\"", "\"unknownGauge\""), "tank"));
        assertNull(ScreenLayout.parse(panel.replace("\"labels\":[]", "\"labels\":[],\"numberField\":{\"x\":70,\"y\":20,\"width\":30,\"height\":12}"), "tank"));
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
