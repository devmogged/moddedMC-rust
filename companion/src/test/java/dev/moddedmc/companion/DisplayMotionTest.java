package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class DisplayMotionTest {
    @Test
    void oppositeViewersTurnIndependentlyAndAccessoriesSampleTheSameTick() {
        var east = new DisplayMotion.Turn(12, 0);
        var west = new DisplayMotion.Turn(12, 0);
        float right = DisplayMotion.target(new Vector3f(1, 0, 0));
        float left = DisplayMotion.target(new Vector3f(-1, 0, 0));
        assertEquals(-2.5f, east.sample(12, 0.5f, right, 0.25f, 5));
        assertEquals(2.5f, west.sample(12, 0.5f, left, 0.25f, 5));
        assertEquals(-5, east.sample(12, 1, right, 0.25f, 5));
        assertEquals(-15, east.sample(14, 1, right, 0.25f, 5));
    }

    @Test
    void chasesAcrossTheWrapAndCanLockBackToAWorkingFace() {
        var turn = new DisplayMotion.Turn(20, 355);
        assertEquals(357.5f, turn.sample(20, 1, 5, 0.25f, 5));
        assertEquals(346.5625f, turn.sample(21, 1, 270, 0.125f, 180));
    }
}
