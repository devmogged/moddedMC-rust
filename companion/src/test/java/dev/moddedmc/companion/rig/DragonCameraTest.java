package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;

class DragonCameraTest {
    // 0.9.88 FabricClientEventHandler.java:65-71,147-157;
    // DragonRideCameraController.java:26-49,129-138.
    @Test
    void firstPersonDoesNotAdvanceThirdPersonBlend() {
        var blend = new DragonCamera.DetachedBlend(15, 1.55f);
        long start = 1_000_000_000L;
        var ground = blend.sample(false, start, 22, 8, 5, 6, .075f);
        assertEquals(new DragonCamera.DetachedOffsets(15, 1.55f, 0, 0), ground);

        var first = blend.sample(true, start + 1_000_000_000L, 22, 8, 5, 6, .075f);
        assertEquals(15.525f, first.zoom(), 0.0001f);
        assertEquals(2.324f, first.height(), 0.0001f);
        assertEquals(.75f, first.lateral(), 0.0001f);
        assertEquals(.9f, first.pitch(), 0.0001f);

        assertEquals(first, blend.sample(false, start + 2_000_000_000L, 15, 1.55f, 0, 0, .075f));
        var resumed = blend.sample(true, start + 3_000_000_000L, 22, 8, 5, 6, .075f);
        assertEquals(22 - (22 - first.zoom()) * Math.pow(.925, 4), resumed.zoom(), .0001);
        assertEquals(8 - (8 - first.height()) * Math.pow(.88, 4), resumed.height(), .0001);
        assertEquals(5 - (5 - first.lateral()) * Math.pow(.85, 4), resumed.lateral(), .0001);
        assertEquals(6 - (6 - first.pitch()) * Math.pow(.85, 4), resumed.pitch(), .0001);
    }
}
