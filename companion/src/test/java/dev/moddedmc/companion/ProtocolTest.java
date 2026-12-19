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
        assertNotEquals(0, advertised & Protocol.COMPACT_CHUNKS);
        assertNotEquals(0, advertised & Protocol.STREAM_COMPRESSION);
        assertNotEquals(0, advertised & Protocol.COMPACT_ENTITY_ANIMATION);
        assertNotEquals(0, advertised & Protocol.LOGICAL_BLOCK_MODELS);
        assertNotEquals(0, advertised & Protocol.MOB_IDENTITY);
        assertNotEquals(0, advertised & Protocol.DISTANT_TERRAIN_LOD);
        assertNotEquals(0, advertised & Protocol.COMPACT_CHUNKS_V5);

        var supported = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE)
                .putShort(Protocol.VERSION)
                .putInt(Protocol.PLAYER_ACTIONS | Protocol.EXTENDED_ENTITY_LEASES
                        | Protocol.COMPACT_CHUNKS | Protocol.STREAM_COMPRESSION
                        | Protocol.COMPACT_ENTITY_ANIMATION
                        | Protocol.LOGICAL_BLOCK_MODELS | Protocol.DISTANT_TERRAIN_LOD | Protocol.COMPACT_CHUNKS_V5)
                .array());
        assertNotNull(supported);
        assertEquals(
                Protocol.PLAYER_ACTIONS | Protocol.EXTENDED_ENTITY_LEASES
                        | Protocol.COMPACT_CHUNKS | Protocol.STREAM_COMPRESSION
                        | Protocol.COMPACT_ENTITY_ANIMATION
                        | Protocol.LOGICAL_BLOCK_MODELS | Protocol.DISTANT_TERRAIN_LOD | Protocol.COMPACT_CHUNKS_V5,
                supported.flags());

        var legacy = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE)
                .putShort(Protocol.VERSION)
                .putInt(Protocol.PLAYER_ACTIONS)
                .array());
        assertNotNull(legacy);
        assertEquals(0, legacy.flags() & Protocol.EXTENDED_ENTITY_LEASES);
        assertEquals(0, legacy.flags() & Protocol.LOGICAL_BLOCK_MODELS);
        assertEquals(0, legacy.flags() & Protocol.DISTANT_TERRAIN_LOD);
        assertEquals(0, legacy.flags() & Protocol.COMPACT_CHUNKS_V5);
    }
}
