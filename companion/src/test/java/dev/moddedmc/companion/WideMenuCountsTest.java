package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.Arrays;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class WideMenuCountsTest {
    @Test
    void decodesUnsignedCountsAndRejectsMalformedFrames() {
        byte[] bytes = ByteBuffer.allocate(40)
                .put(new byte[] {1, 32, (byte) 250, 9})
                .putInt(1024).putInt(-1).array();
        var packet = WideMenuCounts.decode(bytes);
        assertNotNull(packet);
        assertEquals(250, packet.syncId());
        assertEquals(1024L, packet.counts()[0]);
        assertEquals(4294967295L, packet.counts()[1]);
        assertEquals(0L, packet.counts()[8]);
        assertNull(WideMenuCounts.decode(Arrays.copyOf(bytes, 39)));
        bytes[3] = 10;
        assertNull(WideMenuCounts.decode(bytes));
    }
}
