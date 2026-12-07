package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.Map;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class LogicalBlockShapesTest {
    private static byte[] packet(int mode, int... entries) {
        var bytes = ByteBuffer.allocate(16 + entries.length / 2 * 6);
        bytes.put((byte) 1).put((byte) mode).putInt(-1).putInt(-4).putInt(2)
                .putShort((short) (entries.length / 2));
        for (int i = 0; i < entries.length; i += 2)
            bytes.putShort((short) entries[i]).putInt(entries[i + 1]);
        return bytes.array();
    }

    private static byte[] snapshotRuns(int... entries) {
        var bytes = ByteBuffer.allocate(16 + entries.length / 3 * 8);
        bytes.put((byte) 2).put((byte) 0).putInt(-1).putInt(-4).putInt(2)
                .putShort((short) (entries.length / 3));
        for (int i = 0; i < entries.length; i += 3) {
            bytes.putShort((short) entries[i]).putShort((short) entries[i + 1]).putInt(entries[i + 2]);
        }
        return bytes.array();
    }

    @Test
    void sectionRunsPreserveHolesAndBoundaryCells() {
        var update = LogicalBlockShapes.decode(snapshotRuns(0, 3, 42, 4093, 3, 64));
        assertNotNull(update);
        assertEquals(new LogicalBlockShapes.Section(-1, -4, 2), update.section());
        assertTrue(update.replace());
        assertEquals(Map.of(0, 42, 1, 42, 2, 42, 4093, 64, 4094, 64, 4095, 64), update.states());
        assertEquals(update.states(), LogicalBlockShapes.apply(Map.of(3, 42), update));
    }

    @Test
    void rejectsOverlappingAndOutOfRangeRuns() {
        assertNull(LogicalBlockShapes.decode(snapshotRuns(1, 2, 42, 2, 1, 64)));
        assertNull(LogicalBlockShapes.decode(snapshotRuns(4095, 2, 42)));
        assertNull(LogicalBlockShapes.decode(snapshotRuns(0, 0, 42)));
        assertNull(LogicalBlockShapes.decode(snapshotRuns(0, 1, 0)));
        var delta = snapshotRuns(0, 1, 42);
        delta[1] = 1;
        assertNull(LogicalBlockShapes.decode(delta));
    }

    @Test
    void sectionSnapshotRetainsDifferentLogicalIdsAndReplacesOldPositions() {
        var snapshot = LogicalBlockShapes.decode(packet(0, 0, 400_001, 3871, 400_002));
        assertNotNull(snapshot);
        assertEquals(new LogicalBlockShapes.Section(-1, -4, 2), snapshot.section());
        assertTrue(snapshot.replace());
        assertEquals(Map.of(0, 400_001, 3871, 400_002), LogicalBlockShapes.apply(Map.of(9, 42), snapshot));
    }

    @Test
    void deltasReplaceSameCarrierIdentityAndClearVanillaPositions() {
        var delta = LogicalBlockShapes.decode(packet(1, 0, 400_002, 7, 0));
        assertNotNull(delta);
        assertFalse(delta.replace());
        assertEquals(Map.of(0, 400_002), LogicalBlockShapes.apply(Map.of(0, 400_001, 7, 500_000), delta));
        assertNull(LogicalBlockShapes.apply(Map.of(7, 500_000), LogicalBlockShapes.decode(packet(1, 7, 0))));
    }

    @Test
    void rejectsMalformedAndDuplicateEntries() {
        assertNull(LogicalBlockShapes.decode(packet(2)));
        assertNull(LogicalBlockShapes.decode(packet(0, 4096, 42)));
        assertNull(LogicalBlockShapes.decode(packet(0, 1, -1)));
        assertNull(LogicalBlockShapes.decode(packet(1, 1, 42, 1, 43)));
        assertNull(LogicalBlockShapes.decode(new byte[15]));
        var trailing = java.util.Arrays.copyOf(packet(0, 1, 42), 23);
        assertNull(LogicalBlockShapes.decode(trailing));
    }
}
