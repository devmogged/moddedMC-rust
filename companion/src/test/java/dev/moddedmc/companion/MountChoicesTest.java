package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MountChoicesTest {
    private static byte[] one(int count, int flag) {
        byte[] model = "test:item".getBytes(StandardCharsets.US_ASCII);
        return ByteBuffer.allocate(8 + 6 + model.length).put((byte) 1).putInt(12)
                .putShort((short) 8).put((byte) 1).put((byte) model.length)
                .putInt(count).put((byte) flag).put(model).array();
    }

    @Test void decodesSelectionAndEmptyStock() {
        var update = MountChoices.decode(one(7, 1));
        assertNotNull(update);
        assertEquals(12, update.mount());
        assertEquals(8, update.ticks());
        assertEquals("test:item", update.choices().getFirst().model().toString());
        assertEquals(7, update.choices().getFirst().count());
        assertTrue(update.choices().getFirst().selected());
        assertEquals(0, MountChoices.decode(one(0, 1)).choices().getFirst().count());
    }

    @Test void rejectsMalformedPackets() {
        assertNull(MountChoices.decode(one(-1, 1)));
        assertNull(MountChoices.decode(one(100000, 0)));
        assertNull(MountChoices.decode(one(1, 2)));
        assertNull(MountChoices.decode(java.util.Arrays.copyOf(one(1, 1), 10)));
        assertNull(MountChoices.decode(java.util.Arrays.copyOf(one(1, 1), 24)));
    }
}
