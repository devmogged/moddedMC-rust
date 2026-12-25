package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ProtocolTest {
    @Test void compactV5DoesNotSelectGamePackTransport() {
        // An existing V5-capable server can negotiate chunks without offering any pack.
        var result = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE)
                .putShort(Protocol.VERSION).putInt(0x10000).array());
        assertNotNull(result);
        assertEquals(Protocol.COMPACT_CHUNKS_V5, result.flags());
        assertEquals(0, result.flags() & Protocol.GAME_PACK_ASSETS);
        assertNull(result.offer());
        int both = Protocol.COMPACT_CHUNKS_V5 | Protocol.GAME_PACK_ASSETS | Protocol.HASHED_ASSETS;
        var combined = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 52)
                .putShort(Protocol.VERSION).putInt(both).array());
        assertNotNull(combined);
        assertEquals(both, combined.flags());
    }

    @Test void gamePackTransportRequiresAHashedOffer() {
        int mask = Protocol.GAME_PACK_ASSETS;
        assertNotEquals(0, ByteBuffer.wrap(Protocol.hello()).getInt(Short.BYTES) & mask);
        assertNull(Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE)
                .putShort(Protocol.VERSION).putInt(mask).array()));
        var answer = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 52)
                .putShort(Protocol.VERSION).putInt(mask | Protocol.HASHED_ASSETS).array());
        assertNotNull(answer);
        assertEquals(mask | Protocol.HASHED_ASSETS, answer.flags());
        assertNotNull(answer.offer().manifest());
        var http = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 52)
                .putShort(Protocol.VERSION).putInt(Protocol.HASHED_ASSETS).array());
        assertNotNull(http);
        assertEquals(0, http.flags() & mask);
    }

    @Test void coldArchiveSlicesAreAnOptionalBoundedExtension() {
        int archive = Protocol.GAME_PACK_ARCHIVE_SLICES;
        int old = Protocol.GAME_PACK_ASSETS | Protocol.HASHED_ASSETS;
        assertNotEquals(0, ByteBuffer.wrap(Protocol.hello()).getInt(Short.BYTES) & archive);
        var legacy = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 52)
                .putShort(Protocol.VERSION).putInt(old).array());
        assertNotNull(legacy);
        assertEquals(0, legacy.archiveBytes());
        assertNull(Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 52)
                .putShort(Protocol.VERSION).putInt(old | archive).array()));
        assertNull(Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 56)
                .putShort(Protocol.VERSION).putInt(Protocol.HASHED_ASSETS | archive)
                .position(Protocol.HEADER_SIZE + 52).putInt(1024).array()));
        for (int size : new int[]{0, -1, PackFrames.MAX_ARCHIVE_BYTES + 1}) {
            assertNull(Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 56)
                    .putShort(Protocol.VERSION).putInt(old | archive)
                    .position(Protocol.HEADER_SIZE + 52).putInt(size).array()));
        }
        var negotiated = Protocol.answer(ByteBuffer.allocate(Protocol.HEADER_SIZE + 56)
                .putShort(Protocol.VERSION).putInt(old | archive)
                .position(Protocol.HEADER_SIZE + 52).putInt(20_688_184).array());
        assertNotNull(negotiated);
        assertEquals(old | archive, negotiated.flags());
        assertEquals(20_688_184, negotiated.archiveBytes());
        assertNotNull(negotiated.offer().manifest());
    }

    @Test void wholeZipRequiresZipOnlyAndDoesNotChangeLegacyOffer() {
        int old = Protocol.ZIP_ASSETS;
        int game = Protocol.GAME_PACK_ASSETS;
        int whole = Protocol.GAME_PACK_WHOLE_ZIP;
        var legacy = Protocol.answer(ByteBuffer.allocate(26).putShort(Protocol.VERSION).putInt(old)
                .put(new byte[20]).array());
        assertNotNull(legacy);
        assertNull(legacy.wholeZip());
        var exact = ByteBuffer.allocate(62).putShort(Protocol.VERSION).putInt(old | game | whole)
                .put(new byte[20]).put(new byte[32]).putInt(PackFrames.MAX_WHOLE_ZIP_BYTES);
        var negotiated = Protocol.answer(exact.array());
        assertNotNull(negotiated);
        assertNull(negotiated.offer().manifest());
        assertEquals(0, negotiated.archiveBytes());
        assertEquals(PackFrames.MAX_WHOLE_ZIP_BYTES, negotiated.wholeZip().bytes());
        assertEquals("00".repeat(32), negotiated.wholeZip().sha256());
        for (int invalid : new int[]{whole, old | whole, game | whole, old | game | whole | Protocol.GAME_PACK_ARCHIVE_SLICES}) {
            assertNull(Protocol.answer(ByteBuffer.allocate(62).putShort(Protocol.VERSION).putInt(invalid)
                    .put(new byte[20]).put(new byte[32]).putInt(1).array()));
        }
        for (int invalid : new int[]{0, -1, PackFrames.MAX_WHOLE_ZIP_BYTES + 1}) {
            assertNull(Protocol.answer(ByteBuffer.allocate(62).putShort(Protocol.VERSION).putInt(old | game | whole)
                    .put(new byte[20]).put(new byte[32]).putInt(invalid).array()));
        }
        assertNull(Protocol.answer(java.util.Arrays.copyOf(exact.array(), 61)));
    }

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
