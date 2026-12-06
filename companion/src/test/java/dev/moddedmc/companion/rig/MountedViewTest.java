package dev.moddedmc.companion.rig;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class MountedViewTest {
    @Test
    void validatesPoseAndActionBeforeInstallingALease() {
        byte[] action = "test:aim".getBytes(StandardCharsets.US_ASCII);
        var packet = ByteBuffer.allocate(46 + action.length).put((byte) 1).putInt(42)
                .putLong(17).putLong(23).putFloat(0).putFloat(3).putFloat(0)
                .putFloat(90).putFloat(15).putFloat(.75f).put((byte) action.length).put(action);
        var lease = MountedView.Lease.read(packet.array());
        assertNotNull(lease);
        assertEquals(42, lease.id());
        assertEquals(90, lease.yaw());
        assertEquals(15, lease.pitch());
        assertEquals("test:aim", lease.action());
        assertFalse(lease.pointer());
        packet.put(0, (byte) 2);
        assertTrue(MountedView.Lease.read(packet.array()).pointer());
        packet.put(0, (byte) 3);
        var offer = MountedView.Lease.read(packet.array());
        assertNotNull(offer);
        assertTrue(offer.admission());
        assertFalse(offer.pointer());
        assertEquals(42, offer.id());
        packet.put(0, (byte) 4);
        assertNull(MountedView.Lease.read(packet.array()));
        packet.put(0, (byte) 2);
        packet.putFloat(33, Float.POSITIVE_INFINITY);
        assertNull(MountedView.Lease.read(packet.array()));
        packet.putFloat(33, 90).put(45, (byte) 4);
        assertNull(MountedView.Lease.read(packet.array()));
    }
}
