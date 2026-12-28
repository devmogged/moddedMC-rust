package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;

class ImpactSpritesTest {
    @Test
    void twelveStepsOverElevenSpritesHoldTheFirstAndReachTheLast() {
        int[] expected = {0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
        for (int i = 0; i < expected.length; i++) {
            assertEquals(expected[i], ImpactSprites.index(i, 12, 11));
        }
        assertEquals(10, ImpactSprites.index(Integer.MAX_VALUE, 12, 11));
    }

    @Test
    void equalCountsRetainLegacyIndexingIncludingAtClipBoundaries() {
        for (int n = 1; n <= 64; n++) {
            for (int i = -1; i <= n; i++) {
                assertEquals(Math.clamp(i, 0, n - 1), ImpactSprites.index(i, n, n));
            }
        }
    }

    @Test
    void singleAndInvalidCountsNeverDivideByZeroOrEscapeTheSpriteSet() {
        assertEquals(0, ImpactSprites.index(3, 1, 8));
        assertEquals(0, ImpactSprites.index(6, 7, 1));
        for (int invalid : new int[]{-1, 0, 65, Integer.MAX_VALUE}) {
            assertEquals(-1, ImpactSprites.index(0, 12, invalid));
            assertEquals(-1, ImpactSprites.index(0, invalid, 11));
        }
    }
}
