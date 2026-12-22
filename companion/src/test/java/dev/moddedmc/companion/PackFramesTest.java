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
