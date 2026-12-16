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
}
