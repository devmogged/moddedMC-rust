package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;
import org.junit.jupiter.api.Test;

final class PackFramesTest {
    static final String SHA = "ab".repeat(32);

    private static byte[] frame(int request, int total, int offset, byte... data) {
        return ByteBuffer.allocate(PackFrames.HEADER_BYTES + data.length)
                .putInt(request).putInt(total).putInt(offset).put(data).array();
    }

    @Test
    void assemblyAcceptsOnlyOneContiguousObject() throws IOException {
        var request = PackFrames.request(7, "assets/" + SHA);
        assertArrayEquals(new byte[] {0, 0, 0, 7, 1}, Arrays.copyOf(request.encode(), 5));
        var assembly = new PackFrames.Assembly(request);
        assertNull(assembly.append(frame(7, 3, 0, (byte) 5, (byte) 6)));
        assertArrayEquals(new byte[] {5, 6, 7}, assembly.append(frame(7, 3, 2, (byte) 7)));
        assertThrows(IOException.class, () -> assembly.append(frame(7, 3, 2, (byte) 7)));
    }

    @Test
    void wholeZipSlicesUseTheirOwnBoundedRequestKind() throws IOException {
        var r = PackFrames.request(9, "whole/" + SHA + "/31");
        assertEquals(3, r.kind());
        assertEquals(31, r.slice());
        assertEquals(41, r.encode().length);
        assertEquals(PackFrames.ARCHIVE_SLICE_BYTES, r.limit());
        assertThrows(IOException.class, () -> PackFrames.request(9, "whole/" + SHA + "/32"));
        assertThrows(IOException.class, () -> PackFrames.request(9, "whole/" + SHA + "/00"));
        assertThrows(IOException.class, () -> PackFrames.request(9, "archive/" + SHA + "/16"));
    }

    @Test
    void archiveSliceRequestHasFixedIndexAndNormalFrames() throws IOException {
        var request = PackFrames.request(9, "archive/" + SHA + "/15");
        var wire = ByteBuffer.wrap(request.encode());
        assertEquals(PackFrames.SLICE_REQUEST_BYTES, wire.remaining());
        assertEquals(9, wire.getInt());
        assertEquals(2, wire.get());
        byte[] digest = new byte[32];
        wire.get(digest);
        assertEquals(SHA, java.util.HexFormat.of().formatHex(digest));
        assertEquals(15, wire.getInt());
        assertEquals(0, wire.remaining());
        assertThrows(IOException.class, () -> PackFrames.request(9, "archive/" + SHA + "/16"));
        assertThrows(IOException.class, () -> PackFrames.request(9, "archive/" + SHA + "/-1"));
        assertThrows(IOException.class, () -> PackFrames.request(9, "archive/" + SHA + "/00"));
        assertThrows(IOException.class, () -> PackFrames.request(9, "archive/" + SHA + "/0/extra"));
        assertThrows(IOException.class, () -> new PackFrames.Assembly(request)
                .append(frame(9, PackFrames.ARCHIVE_SLICE_BYTES + 1, 0, (byte) 1)));
        assertArrayEquals(new byte[] {3, 4},
                new PackFrames.Assembly(request).append(frame(9, 2, 0, (byte) 3, (byte) 4)));
    }

    @Test
    void inconsistentSequenceAndSizesFailClosed() throws IOException {
        var request = PackFrames.request(7, "manifest-" + SHA + ".json");
        assertThrows(IOException.class, () -> PackFrames.request(7, "other"));
        assertThrows(IOException.class, () -> PackFrames.request(7, "assets/../local"));
        assertThrows(IOException.class, () -> new PackFrames.Assembly(request).append(frame(8, 1, 0, (byte) 2)));
        assertThrows(IOException.class, () -> new PackFrames.Assembly(request).append(frame(7, Integer.MAX_VALUE, 0, (byte) 2)));
        assertThrows(IOException.class, () -> new PackFrames.Assembly(request).append(frame(7, -1, 0)));
        assertThrows(IOException.class, () -> new PackFrames.Assembly(request).append(frame(7, 3, 1, (byte) 2)));
        assertThrows(IOException.class, () -> new PackFrames.Assembly(request).append(frame(7, 1, 0)));
        assertArrayEquals(new byte[0], new PackFrames.Assembly(request).append(frame(7, 0, 0)));
    }
}
