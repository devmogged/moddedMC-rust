package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

class CustomParticlesTest {
    @Test
    void cindervaneTrailUsesFractionalFramesAndStartsFadingAtThirtyFivePercent() {
        var trail = new CustomParticles.Trail(.5f, new net.minecraft.world.phys.Vec3(1, .48, .08),
                .9f, .9f, 1f, .35f, false);
        assertTrue(trail.valid());
        assertEquals(0, trail.frameAt(.49f, 17));
        assertEquals(1, trail.frameAt(.5f, 17));
        assertEquals(16, trail.frameAt(8.7f, 17));
        assertEquals(.9f, trail.alphaAt(3.15f, .35f, 1, .65f), .00001f);
        assertEquals(.45f, trail.alphaAt(6.075f, .675f, 1, .65f), .00001f);
        assertEquals(0f, trail.alphaAt(9, 1, 1, .65f));
    }

    @Test
    void volitansTrailFadesInAcrossHalfATickAndThenUsesQuadraticFade() {
        var trail = new CustomParticles.Trail(.5f, new net.minecraft.world.phys.Vec3(1, 1, 1),
                1f, .94f, .8f, .7f, true);
        assertTrue(trail.valid());
        assertEquals(10, trail.frameAt(5, 20));
        assertEquals(.5f * .975f * .975f, trail.alphaAt(.25f, .025f, .5f, 1), .00001f);
        assertEquals(.25f, trail.alphaAt(5, .5f, .5f, 1), .00001f);
    }

    @Test
    void chargedTrailInterpolatesPaletteAndSmoothlyFadesIn() {
        var white = new net.minecraft.world.phys.Vec3(1, 1, 1);
        var purple = new net.minecraft.world.phys.Vec3(.5, .2, .8);
        var trail = new CustomParticles.Trail(.5f, white, .8f, .92f, .8f, .4f,
                false, java.util.List.of(white, purple), true, false, false);
        assertTrue(trail.valid());
        assertEquals(white, trail.colorAt(0));
        assertEquals(white.lerp(purple, .5), trail.colorAt(.5f));
        assertEquals(purple, trail.colorAt(1));
        assertEquals(0f, trail.alphaAt(0, 0, 1, .55f));
        assertEquals(.4f, trail.alphaAt(.5f, .05f, 1, .55f), .00001f);
        assertEquals(.8f, trail.alphaAt(4.5f, .45f, 1, .55f), .00001f);
    }

    @Test
    void upwardBurstUsesReleasedRiseSpeedAndSmoothFade() {
        var burst = new CustomParticles.Burst(13, new net.minecraft.world.phys.Vec3(1, .72, .16),
                .9f, .35f, .93f, .22, .50, .1, .85);
        assertTrue(burst.valid(24));
        var shallow = burst.velocity(0, 0, 0);
        var steep = burst.velocity(.25, 1, 1);
        assertEquals(.22, shallow.length(), .00001);
        assertEquals(.022, shallow.y, .00001);
        assertEquals(.50, steep.length(), .00001);
        assertEquals(.425, steep.y, .00001);
        assertEquals(.9f, burst.alphaAt(.15f, .85f), .00001f);
        assertEquals(.45f, burst.alphaAt(.575f, .85f), .00001f);
        assertEquals(0f, burst.alphaAt(1, .85f));
    }

    @Test
    void dustFadesInThenOutAndFumesHoldTheirInitialOpacity() {
        var dust = new CustomParticles.RisingSmoke(9, .22f, 1f, .55f, 1f,
                .025f, .86f, -.01, 1, .86, 0, .22f, false);
        assertTrue(dust.valid(18));
        assertEquals(0f, dust.alphaAt(0, 20));
        assertEquals(.25f, dust.alphaAt(2, 20), .00001f);
        assertEquals(0f, dust.alphaAt(20, 20), .00001f);
        var fume = new CustomParticles.RisingSmoke(24, .55f, 1f, .78f, 1f,
                .008f, .92f, 0, 1, .92, .025, 0, true);
        assertTrue(fume.valid(48));
        assertEquals(.78f, fume.alphaAt(33, 60), .00001f);
        assertEquals(0f, fume.alphaAt(60, 60), .00001f);
    }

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
