package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ProtocolTest {
    @Test void helloAdvertisesExtendedEntityLeasesAndAnswerMasksIt() {
        var hello = ByteBuffer.wrap(Protocol.hello());
        assertEquals(Protocol.VERSION, hello.getShort());
        int advertised = hello.getInt();
        assertNotEquals(0, advertised & Protocol.EXTENDED_ENTITY_LEASES);
        assertNotEquals(0, advertised & Protocol.LOGICAL_BLOCK_MODELS);
        assertNotEquals(0, advertised & Protocol.MOB_IDENTITY);
        assertNotEquals(0, advertised & Protocol.DISTANT_TERRAIN_LOD);
        assertEquals(0, advertised & 0x0400, "The companion has no compact chunk decoder");

        var supported = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE)
                .putShort(Protocol.VERSION)
                .putInt(Protocol.PLAYER_ACTIONS | Protocol.EXTENDED_ENTITY_LEASES
                        | Protocol.LOGICAL_BLOCK_MODELS | Protocol.DISTANT_TERRAIN_LOD)
                .array());
        assertNotNull(supported);
        assertEquals(
                Protocol.PLAYER_ACTIONS | Protocol.EXTENDED_ENTITY_LEASES
                        | Protocol.LOGICAL_BLOCK_MODELS | Protocol.DISTANT_TERRAIN_LOD,
                supported.flags());

        var legacy = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE)
                .putShort(Protocol.VERSION)
                .putInt(Protocol.PLAYER_ACTIONS)
                .array());
        assertNotNull(legacy);
        assertEquals(0, legacy.flags() & Protocol.EXTENDED_ENTITY_LEASES);
        assertEquals(0, legacy.flags() & Protocol.LOGICAL_BLOCK_MODELS);
        assertEquals(0, legacy.flags() & Protocol.DISTANT_TERRAIN_LOD);
    }
}
