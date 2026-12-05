package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class BeamDetailsTest {
    @Test
    void fastLinesAreSeededAndStayWithinReleasedCoverage() {
        // RaevyxBeamLightningRenderer.java:68-76; BeamGrainRenderer.java:145-226.
        assertTrue(BeamDetails.fastLines(100, 0, 1234).isEmpty());
        var lines = BeamDetails.fastLines(100, 20, 1234);
        assertFalse(lines.isEmpty());
        assertEquals(lines, BeamDetails.fastLines(100, 20, 1234));
        assertNotEquals(lines, BeamDetails.fastLines(100, 20, 4321));
        for (var line : lines) {
            assertTrue(line.start() >= 0 && line.end() <= 75 && line.end() > line.start());
            assertTrue(line.width() > 0 && line.width() <= .375f);
            assertTrue(line.radius() >= 0 && line.radius() <= .5f);
            assertTrue(line.alpha() > .01f && line.alpha() <= .85f);
            assertTrue(line.frame() >= 0 && line.frame() < 16);
        }
    }

    @Test
    void survivingEmissionMovesThreeBlocksPerTickAndAnimates() {
        // BeamGrainRenderer.java:176-226: fixed speed, shrinking size, quarter-tick frames.
        var before = BeamDetails.fastLines(200, 20, 1234);
        var after = BeamDetails.fastLines(200, 20.5f, 1234);
        int matched = 0;
        for (var a : before) for (var b : after) {
            if (a.angle() != b.angle() || a.start() <= 0 || a.end() >= 150
                    || b.start() <= 0 || b.end() >= 150) continue;
            assertEquals(1.5f, (b.start()+b.end()-a.start()-a.end())*.5f, .0001f);
            assertTrue(b.width() < a.width());
            assertEquals((a.frame()+2)%16, b.frame());
            matched++;
        }
        assertTrue(matched > 0);
    }
}
