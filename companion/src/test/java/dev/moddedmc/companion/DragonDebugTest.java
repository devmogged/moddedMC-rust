package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class DragonDebugTest {
    @Test
    void snapshotsExpireByTheirOwnLastUpdate() {
        assertFalse(DragonDebug.snapshotExpired(140, 100));
        assertTrue(DragonDebug.snapshotExpired(141, 100));
        assertFalse(DragonDebug.snapshotExpired(141, 110));
    }

    @Test
    void pathColorsDistinguishModesAndProgress() {
        int ground = DragonDebug.pathColor("ground", false);
        assertEquals(0xFF33FF3F, ground);
        assertEquals(0xFFBF59FF, DragonDebug.pathColor("flight", false));
        assertEquals(0xFF19D8FF, DragonDebug.pathColor("swim", false));
        assertEquals(0xFFFFAD1E, DragonDebug.pathColor("flight", true));
        assertEquals(0xFFFF720C, DragonDebug.nodeColor(0, 1, ground));
        assertEquals(0xFFFFE519, DragonDebug.nodeColor(1, 1, ground));
        assertEquals(ground, DragonDebug.nodeColor(2, 1, ground));
        assertEquals(0xFFFF720C, DragonDebug.segmentColor(0, 1, ground));
        assertEquals(ground, DragonDebug.segmentColor(1, 1, ground));
    }

    @Test
    void staleOrOccludedContactsAreGray() {
        assertEquals(0xFFAAAAAA, DragonDebug.awarenessColor(5, "visible", true));
        assertEquals(0xFFAAAAAA, DragonDebug.awarenessColor(0, "not_visible", true));
        assertEquals(0xFF45FF65, DragonDebug.awarenessColor(4, "visible", true));
        assertEquals(0xFFFFBB38, DragonDebug.awarenessColor(4, "visible", false));
    }
}
