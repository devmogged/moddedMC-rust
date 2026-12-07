package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import java.util.Set;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class DisplayVisibilityTest {
    @Test
    void reloadReplacesMembershipAndReconnectRejectsStaleState() {
        var tags = Set.of(Identifier.parse("test:revealing"));
        var track = Identifier.parse("railways:track_phantom");
        var stick = Identifier.parse("minecraft:stick");
        var brush = Identifier.parse("railways:paint_brush");
        DisplayVisibility.clear();
        try {
            assertFalse(DisplayVisibility.tagReveals(tags, track, null));
            apply(4, "\"railways:track_phantom\"");
            assertTrue(DisplayVisibility.tagReveals(tags, track, null));
            assertTrue(DisplayVisibility.tagReveals(tags, null, track));
            apply(5, "\"minecraft:stick\",\"railways:paint_brush\"");
            assertFalse(DisplayVisibility.tagReveals(tags, track, null));
            assertTrue(DisplayVisibility.tagReveals(tags, stick, null));
            assertTrue(DisplayVisibility.tagReveals(tags, track, brush));
            apply(4, "\"railways:track_phantom\"");
            assertFalse(DisplayVisibility.tagReveals(tags, track, null));
            assertTrue(DisplayVisibility.tagReveals(tags, stick, null));
            apply(6, "");
            assertFalse(DisplayVisibility.tagReveals(tags, stick, brush));
            DisplayVisibility.clear();
            apply(1, "\"railways:track_phantom\"");
            assertTrue(DisplayVisibility.tagReveals(tags, track, null));
        } finally {
            DisplayVisibility.clear();
        }
    }

    private static void apply(long generation, String members) {
        DisplayVisibility.apply(("{\"version\":1,\"generation\":" + generation +
                ",\"tags\":{\"test:revealing\":[" + members + "]}}").getBytes(StandardCharsets.UTF_8));
    }
}
