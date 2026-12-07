package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.UUID;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ActorUsePredictionTest {
    private static final UUID IDENTITY = UUID.fromString("12345678-1234-4321-9876-123456789abc");

    private static byte[] packet(int version, int id) {
        return ByteBuffer.allocate(21).put((byte) version).putInt(id)
                .putLong(IDENTITY.getMostSignificantBits()).putLong(IDENTITY.getLeastSignificantBits()).array();
    }

    @Test
    void predictionRequiresBothTheNetworkIdAndUuid() {
        var update = ActorUsePrediction.decode(packet(1, 42));
        assertNotNull(update);
        assertTrue(update.matches(42, IDENTITY));
        assertFalse(update.matches(43, IDENTITY));
        assertFalse(update.matches(42, new UUID(0, 0)));
    }

    @Test
    void rejectsMalformedPayloadsAndUnknownVersions() {
        assertNull(ActorUsePrediction.decode(new byte[20]));
        assertNull(ActorUsePrediction.decode(new byte[22]));
        assertNull(ActorUsePrediction.decode(packet(2, 42)));
        assertNull(ActorUsePrediction.decode(packet(1, -1)));
    }
}
