package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.UUID;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class BoatAccelerationTest {
    @Test
    void validatesVersionMountIdentityAndFactor() {
        var id = UUID.fromString("12121212-1212-1212-1212-121212121212");
        var packet = ByteBuffer.allocate(25).put((byte) 1).putInt(42)
                .putLong(id.getMostSignificantBits()).putLong(id.getLeastSignificantBits())
                .putFloat(.25f);
        var lease = BoatAcceleration.Lease.read(packet.array());
        assertNotNull(lease);
        assertEquals(.25f, lease.factor());
        assertTrue(lease.matches(42, id));
        assertFalse(lease.matches(41, id));
        assertFalse(lease.matches(42, new UUID(0, 0)));
        packet.putFloat(21, Float.NaN);
        assertNull(BoatAcceleration.Lease.read(packet.array()));
        packet.putFloat(21, 1.01f);
        assertNull(BoatAcceleration.Lease.read(packet.array()));
        packet.putFloat(21, 1).put(0, (byte) 2);
        assertNull(BoatAcceleration.Lease.read(packet.array()));
        assertNull(BoatAcceleration.Lease.read(new byte[24]));
    }
}
