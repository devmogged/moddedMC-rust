package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

class CustomParticlesTest {
    @Test
    void risingSmokeKeepsItsOpacityUntilTheReleasedFadeWindow() {
        var smoke = new CustomParticles.RisingSmoke(40, 1.5f, 1.65f, .9f, 1.006f,
                .0025f, .96f, .00035, .055);
        assertTrue(smoke.valid(100));
        assertEquals(165, smoke.totalLifetime(100));
        assertEquals(230, smoke.totalLifetime(139));
        assertEquals(.9f, smoke.alphaAt(150, 100));
        assertEquals(.42f, smoke.alphaAt(158, 100), .00001f);
        assertEquals(0f, smoke.alphaAt(165, 100), .00001f);
    }
}
