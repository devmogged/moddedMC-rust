package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

import net.minecraft.core.BlockPos;
import org.junit.jupiter.api.Test;

final class SymmetryMirrorPresentationTest {
    @Test
    void releasedModelsAndTurnsUseTheExactSavedSelection() {
        BlockPos pos = new BlockPos(0, 150, 0);
        var plane = SymmetryMirrorPresentation.geometry(pos, 1, 0);
        assertEquals("create:moddedmc/parts/symmetry_effect/plane", plane.model().toString());
        assertEquals(38, plane.faces());
        assertEquals(0f, plane.angle());
        assertEquals(90f, SymmetryMirrorPresentation.geometry(pos, 1, 1).angle());
        var cross = SymmetryMirrorPresentation.geometry(pos, 2, 1);
        assertEquals("create:moddedmc/parts/symmetry_effect/crossplane", cross.model().toString());
        assertEquals(56, cross.faces());
        assertEquals(45f, cross.angle());
        var triple = SymmetryMirrorPresentation.geometry(pos, 3, 0);
        assertEquals("create:moddedmc/parts/symmetry_effect/tripleplane", triple.model().toString());
        assertEquals(68, triple.faces());
        assertEquals(0f, triple.angle());
        assertNull(SymmetryMirrorPresentation.geometry(pos, 0, 0));
        assertNull(SymmetryMirrorPresentation.geometry(pos, 3, 1));
    }

    @Test
    void bobUsesOriginalLocalTickFractionAndAmplitude() {
        assertEquals(.2f, SymmetryMirrorPresentation.height(0, 0), 1e-6);
        assertEquals(.4f, SymmetryMirrorPresentation.height(25, (float) (8 * Math.PI - 25)), 1e-5);
        assertEquals(0f, SymmetryMirrorPresentation.height(75, (float) (24 * Math.PI - 75)), 1e-5);
    }
}
