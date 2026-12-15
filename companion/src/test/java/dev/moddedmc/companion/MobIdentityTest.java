package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.UUID;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MobIdentityTest {
    @Test void pairingNeedsTheExactEntityAndRegisteredName() {
        byte[] header = HexFormat.of().parseHex("01000001230123456789abcdef0123456789abcdef");
        var uuid = UUID.fromString("01234567-89ab-cdef-0123-456789abcdef");
        var bytes = packet(header, "demo:cave_bird");
        var identity = MobIdentity.decode(bytes);
        assertNotNull(identity);
        assertEquals("demo:cave_bird", identity.kind().toString());
        assertTrue(identity.matches(291, uuid));
        assertFalse(identity.matches(292, uuid));
        assertFalse(identity.matches(291, new UUID(0, 0)));
        for (String bad : new String[]{"", "demo:", "Demo:bird", "bird", "minecraft:phantom", "demo:bird\n"})
            assertNull(MobIdentity.decode(packet(header, bad)));
        assertNull(MobIdentity.decode(Arrays.copyOf(header, header.length - 1)));
        assertNull(MobIdentity.decode(packet(header, "demo:" + "a".repeat(32768))));
        bytes[0] = 2;
        assertNull(MobIdentity.decode(bytes));
    }

    private static byte[] packet(byte[] header, String kind) {
        byte[] name = kind.getBytes(StandardCharsets.US_ASCII);
        var bytes = Arrays.copyOf(header, header.length + name.length);
        System.arraycopy(name, 0, bytes, header.length, name.length);
        return bytes;
    }
}
