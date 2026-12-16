package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ScreenLayoutTest {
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
