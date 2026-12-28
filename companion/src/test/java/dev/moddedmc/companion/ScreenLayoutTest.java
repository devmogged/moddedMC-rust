package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ScreenLayoutTest {
    @Test
    void mountedPreviewRequiresAReservedMarkerAndBoundedCoordinates() {
        String json = """
            {"menu":{"version":1,"title":"Inventory","width":176,"height":166,
              "texture":"textures/gui/menu.png","textureWidth":256,"textureHeight":256,
              "containerSlots":18,"stateSlot":17,"slots":[],
              "inventory":{"x":8,"y":84,"hotbarY":142},
              "layers":[],"buttons":[],"labels":[],
              "mountedPreview":{"x":26,"y":18,"width":52,"height":52,
                "scale":10,"originX":25,"originY":42,"mouseY":18}}}
            """;
        var layout = ScreenLayout.parse(json, "menu");
        assertNotNull(layout);
        var p = layout.mountedPreview();
        assertEquals(51, p.x() + p.originX());
        assertEquals(60, p.y() + p.originY());
        assertEquals(36, p.y() + p.mouseY());
        assertNull(ScreenLayout.parse(json.replace("\"stateSlot\":17", "\"stateSlot\":-1"), "menu"));
        assertNull(ScreenLayout.parse(json.replace("\"scale\":10", "\"scale\":0"), "menu"));
        assertNull(ScreenLayout.parse(json.replace("\"originX\":25", "\"originX\":53"), "menu"));
        assertNull(ScreenLayout.parse(json.replace("\"originY\":42", "\"originY\":-1"), "menu"));
        assertNull(ScreenLayout.parse(json.replace("\"mouseY\":18", "\"mouseY\":53"), "menu"));
        assertNull(ScreenLayout.parse(json.replace("\"x\":26", "\"x\":150"), "menu"));
        assertNull(ScreenLayout.parse(json.replace("\"mountedPreview\":",
                "\"preview\":{\"model\":\"demo:actor\",\"x\":1,\"y\":1,"
                + "\"width\":20,\"height\":20,\"scale\":8},\"mountedPreview\":"), "menu"));
    }

    @Test
    void independentFixedModelPreviewsRemainValid() {
        String json = """
            {"menu":{"version":1,"title":"Inventory","width":176,"height":166,
              "texture":"textures/gui/menu.png","textureWidth":256,"textureHeight":256,
              "containerSlots":18,"stateSlot":17,"slots":[],
              "inventory":{"x":8,"y":84,"hotbarY":142},
              "layers":[],"buttons":[],"labels":[],
              "preview":{"model":"demo:actor","x":25,"y":7,
                "width":52,"height":67,"scale":28}}}
            """;
        var layout = ScreenLayout.parse(json, "menu");
        assertNotNull(layout);
        assertNull(layout.mountedPreview());
        assertEquals("demo:actor", layout.preview().model());
    }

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
