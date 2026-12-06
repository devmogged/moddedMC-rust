package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;

class MusketPresentationTest {
    @Test void acceptsLegacyAndChecksummedReloadState() {
        assertEquals(-1, MusketPresentation.reloadStage(new byte[] {1}));
        byte[] state = {'M', 'S', 'R', 'L', 1, 2, 1, 0, 0x58};
        assertEquals(2, MusketPresentation.reloadStage(state));
        state[8]++;
        assertEquals(0, MusketPresentation.reloadStage(state));
    }

    @Test void usesServerScopeDefaultForInvalidClientOverrides() {
        assertEquals(4, MusketPresentation.zoom("4", 3));
        assertEquals(3, MusketPresentation.zoom(null, 3));
        assertEquals(3, MusketPresentation.zoom("NaN", 3));
        assertEquals(3, MusketPresentation.zoom("Infinity", 3));
        assertEquals(3, MusketPresentation.zoom("0", 3));
    }
}
