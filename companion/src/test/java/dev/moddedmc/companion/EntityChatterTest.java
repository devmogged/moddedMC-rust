package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class EntityChatterTest {
    @Test
    void revealAndVoiceFollowCodePointsAndRenderTime() {
        long start = 1_000_000_000L;
        var reveal = new EntityChatter.Reveal("A ! B\uD83D\uDE00C", start);
        assertEquals(0, reveal.visibleCount(start + 41_000_000L));
        assertEquals(1, reveal.visibleCount(start + 42_000_000L));
        assertTrue(reveal.nextBlip(1, start + 42_000_000L));
        assertFalse(reveal.nextBlip(7, start + 75_000_000L));
        assertTrue(reveal.nextBlip(7, start + 76_000_000L));
        assertTrue(reveal.nextBlip(7, start + 110_000_000L));
        assertFalse(reveal.nextBlip(7, start + 144_000_000L));
        assertEquals(7, reveal.visibleCount(start + 500_000_000L));
    }
}
