package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;
import net.minecraft.world.phys.Vec3;

import static org.junit.jupiter.api.Assertions.*;

class ArcFramesTest {
    @Test
    void beamUsesAnimatedMouthEvenWhenFarFromServerFallback() {
        Vec3 fallback = new Vec3(-10, 0, 0);
        Vec3 midpoint = new Vec3(100, 70, 100);
        Vec3 locator = new Vec3(99, 73, 102);
        assertEquals(new Vec3(-1, 3, 2), ArcFrames.beamOrigin(fallback, midpoint, locator));
        assertEquals(fallback, ArcFrames.beamOrigin(fallback, midpoint, null));
    }

    @Test
    void expandingImpactUsesLinearRadiusAndQuadraticOpacity() {
        float[] ages = {0, 4, 8, 12, 15.5f, 16};
        float[] radii = {6.4f, 14, 21.6f, 29.2f, 35.85f, 36.8f};
        float[] alphas = {1, 0.9375f, 0.75f, 0.4375f, 0.0615234375f, 0};
        for (int i = 0; i < ages.length; i++) {
            float progress = ages[i] / 16;
            assertEquals(radii[i], ArcFrames.expandingRadius(6.4f, 36.8f, progress), 1e-5);
            assertEquals(alphas[i], ArcFrames.quadraticOpacity(progress), 1e-6);
        }
        assertEquals(7.56f, ArcFrames.expandingRadius(2.24f, 12.88f, 0.5f), 1e-5);
    }

    @Test
    void fissureGrowsFromSeventyTwoPercentInFiveTicks() {
        assertEquals(6.48f, ArcFrames.decalWindow(9, 140, 0, .72f, false).size(), 1e-5);
        assertEquals(7.74f, ArcFrames.decalWindow(9, 140, 2.5f, .72f, false).size(), 1e-5);
        assertEquals(9, ArcFrames.decalWindow(9, 140, 5, .72f, false).size(), 1e-5);
        assertEquals(9, ArcFrames.decalWindow(9, 140, 130, .72f, false).size(), 1e-5);
        assertEquals(0.5f, ArcFrames.decalWindow(0.1f, 140, 5, .72f, false).size(), 1e-6);
    }

    @Test
    void fissureFadesOnlyInFinalEighteenPercentAndExpires() {
        assertEquals(1, ArcFrames.decalWindow(9, 140, 0, .72f, false).alpha(), 1e-6);
        assertEquals(1, ArcFrames.decalWindow(9, 140, 114.8f, .72f, false).alpha(), 1e-6);
        assertEquals(0.5f, ArcFrames.decalWindow(9, 140, 127.4f, .72f, false).alpha(), 1e-6);
        assertNotNull(ArcFrames.decalWindow(9, 140, 139.99f, .72f, false));
        assertNull(ArcFrames.decalWindow(9, 140, 140, .72f, false));
        assertNull(ArcFrames.decalWindow(9, 1, 1, .72f, false));
        assertNull(ArcFrames.decalWindow(9, 0, 0, .72f, false));
    }

    @Test
    void ordinaryGroundCrackStartsAtFourBlocksAndFadesThroughoutItsLife() {
        assertEquals(4, ArcFrames.decalWindow(7, 34, 0, 4f / 7, true).size(), 1e-6);
        assertEquals(7, ArcFrames.decalWindow(7, 34, 5, 4f / 7, true).size(), 1e-6);
        assertEquals(.75f, ArcFrames.decalWindow(7, 34, 17, 4f / 7, true).alpha(), 1e-6);
        assertNull(ArcFrames.decalWindow(7, 34, 34, 4f / 7, true));
    }

    @Test
    void beamTilesFadeAtSeamsAndReachFullOpacityInside() {
        assertEquals(0, ArcFrames.edgeFade(0, 0.28f), 1e-6);
        assertEquals(0, ArcFrames.edgeFade(1, 0.28f), 1e-6);
        assertEquals(0.5f, ArcFrames.edgeFade(0.14f, 0.28f), 1e-6);
        assertEquals(1, ArcFrames.edgeFade(0.5f, 0.28f), 1e-6);
    }

    @Test
    void animatedFramesSpanLifetimeAndClampAtBothEnds() {
        assertEquals(0, ArcFrames.textureIndex(-1, 5, 17));
        assertEquals(0, ArcFrames.textureIndex(0, 5, 17));
        assertEquals(8, ArcFrames.textureIndex(2.5f, 5, 17));
        assertEquals(16, ArcFrames.textureIndex(5, 5, 17));
        assertEquals(0, ArcFrames.textureIndex(2.5f, 5, 1));
    }

    @Test
    void growingArcFlashesThenRetracts() {
        var initial = ArcFrames.window(0, 5, true);
        assertEquals(initial.start(), initial.end());
        var growing = ArcFrames.window(1, 5, true);
        assertEquals(0, growing.start(), 1e-6);
        assertEquals(0.875f, growing.end(), 1e-6);
        var flash = ArcFrames.window(2.5f, 5, true);
        assertEquals(1, flash.end(), 1e-6);
        assertEquals(1.32f, flash.pulse(), 1e-6);
        var retract = ArcFrames.window(4, 5, true);
        assertTrue(retract.start() > 0 && retract.start() < 1);
        var expired = ArcFrames.window(5, 5, true);
        assertEquals(expired.start(), expired.end());
    }

    @Test
    void fadingArcRetainsFullLengthAndFadesAtEnd() {
        var full = ArcFrames.window(3.5f, 5, false);
        assertEquals(0, full.start(), 1e-6);
        assertEquals(1, full.end(), 1e-6);
        assertEquals(1, full.alpha(), 1e-6);
        assertEquals(0.5f, ArcFrames.window(4.25f, 5, false).alpha(), 1e-6);
        assertEquals(0, ArcFrames.window(5, 5, false).alpha(), 1e-6);
    }
}
