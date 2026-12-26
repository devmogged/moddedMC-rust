package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ManagedButtonCursorPolicyTest {
    private static final String EXTRA = ", \"cursorWhen\":\"cursor_start\", \"labelKey\":\"gui.saintsdragons.draconic_crucible.button\"";
    private static final String SHELL = """
        {"demo":{"version":1,"title":"Demo","width":176,"height":166,
          "texture":"textures/gui/demo.png","textureWidth":256,"textureHeight":256,
          "containerSlots":9,"stateSlot":1,"slots":[],
          "inventory":{"x":8,"y":84,"hotbarY":142},"layers":[],"labels":[],
          "buttons":[{"slot":1,"x":10,"y":20,"u":0,"v":0,"hoverV":8,"pressedV":16,
          "width":8,"height":8,"enabledWhen":"can_start","label":"Crucible control"%s}]}}
        """;
    @Test void ordinaryButtonsAndUnacknowledgedOptInsKeepTheEmptyCursorRule() {
        var ordinary = ScreenLayout.parse(SHELL.formatted(""), "demo").buttons().getFirst();
        assertTrue(ordinary.acceptsCursor(true, false));
        assertFalse(ordinary.acceptsCursor(false, false));
        assertFalse(ordinary.acceptsCursor(false, true));
        assertNull(ordinary.labelKey());
        var opt = ScreenLayout.parse(SHELL.formatted(EXTRA), "demo").buttons().getFirst();
        assertFalse(opt.acceptsCursor(false, false));
        assertTrue(opt.acceptsCursor(false, true));
        assertTrue(opt.acceptsCursor(true, false));
        assertEquals("gui.saintsdragons.draconic_crucible.button", opt.labelKey());
        assertEquals("Crucible control", opt.label());
    }

    @Test void cursorOptInRequiresTheStateBearingButtonAndBoundedKeys() {
        var valid = SHELL.formatted(EXTRA);
        assertNull(ScreenLayout.parse(valid.replace("\"stateSlot\":1", "\"stateSlot\":2"), "demo"));
        assertNull(ScreenLayout.parse(valid.replace("\"stateSlot\":1", "\"stateSlot\":-1"), "demo"));
        assertNull(ScreenLayout.parse(valid.replace("cursor_start", "bad/trigger"), "demo"));
        assertNull(ScreenLayout.parse(valid.replace("gui.saintsdragons.draconic_crucible.button", "x".repeat(65)), "demo"));
    }
}
