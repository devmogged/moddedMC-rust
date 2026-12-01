package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;

class ShipCameraTest {
    @Test
    void scrollUsesReleaseStepAndBounds() {
        assertEquals(5.8f, ShipCamera.nextZoom(6, 1), 0.00001f);
        assertEquals(6.2f, ShipCamera.nextZoom(6, -1), 0.00001f);
        assertEquals(5f, ShipCamera.nextZoom(6, 100));
        assertEquals(20f, ShipCamera.nextZoom(6, -100));
    }
}
