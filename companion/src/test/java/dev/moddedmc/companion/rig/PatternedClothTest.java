package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PatternedClothTest {
    @Test
    void staffMotionInterpolatesAcrossTickBoundaries() {
        float previous = PatternedCloth.staffBend(12, 1, 13, false);
        float next = PatternedCloth.staffBend(13, 1, 13, false);
        assertEquals(previous, PatternedCloth.staffBend(13, 0, 13, false), 1e-6f);
        assertEquals((previous + next) / 2, PatternedCloth.staffBend(13, 0.5f, 13, false), 1e-6f);
    }

    @Test
    void rainAndStrongWindIncreaseTheBend() {
        float calm = PatternedCloth.staffBend(1, 1, 0, false);
        float strong = PatternedCloth.staffBend(1, 1, 20, false);
        float rain = PatternedCloth.staffBend(1, 1, 20, true);
        assertTrue(calm > 0 && calm < strong && strong < rain);
        assertTrue(rain <= Math.toRadians(6.75));
    }
}
