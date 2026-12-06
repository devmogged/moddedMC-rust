package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

final class LocalFovTest {
    private static byte[] packet(int version, float scale, int ticks) {
        return ByteBuffer.allocate(11).put((byte) version).putInt(12)
                .putFloat(scale).putShort((short) ticks).array();
    }

    @Test void acceptsBoundedLeaseAndClear() {
        assertEquals(new LocalFov.Update(12, .25f, 40), LocalFov.decode(packet(1, .25f, 40)));
        assertEquals(0, LocalFov.decode(packet(1, 1, 0)).ticks());
        assertNull(LocalFov.decode(packet(2, .25f, 40)));
        assertNull(LocalFov.decode(packet(1, Float.NaN, 40)));
        assertNull(LocalFov.decode(packet(1, .01f, 40)));
        assertNull(LocalFov.decode(packet(1, 1, 1201)));
    }
}
