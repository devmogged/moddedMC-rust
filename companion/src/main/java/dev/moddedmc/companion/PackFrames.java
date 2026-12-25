package dev.moddedmc.companion;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.HexFormat;

/** Wire framing for an object from the currently offered resource pack. */
final class PackFrames {
    static final int REQUEST_BYTES = 37;
    static final int SLICE_REQUEST_BYTES = REQUEST_BYTES + Integer.BYTES;
    static final int HEADER_BYTES = 12;
    static final int CHUNK_BYTES = 64 * 1024;
    static final int FRAME_BYTES = HEADER_BYTES + CHUNK_BYTES;
    static final int MANIFEST_BYTES = 24 * 1024 * 1024;
    static final int ASSET_BYTES = 8 * 1024 * 1024;
    static final int ARCHIVE_SLICE_BYTES = 4 * 1024 * 1024;
    static final int MAX_ARCHIVE_BYTES = 64 * 1024 * 1024;
    static final int MAX_WHOLE_ZIP_BYTES = 128 * 1024 * 1024;
    private static final HexFormat HEX = HexFormat.of();

    private PackFrames() {}

    record Request(int id, int kind, byte[] hash, int slice) {
        Request(int id, int kind, byte[] hash) { this(id, kind, hash, -1); }

        int limit() {
            return kind == 0 ? MANIFEST_BYTES : (kind == 2 || kind == 3) ? ARCHIVE_SLICE_BYTES : ASSET_BYTES;
        }

        byte[] encode() {
            var data = ByteBuffer.allocate((kind == 2 || kind == 3) ? SLICE_REQUEST_BYTES : REQUEST_BYTES)
                    .putInt(id).put((byte) kind).put(hash);
            if (kind == 2 || kind == 3) data.putInt(slice);
            return data.array();
        }
    }

    static Request request(int id, String key) throws IOException {
        if (id < 1) throw new IOException("Invalid pack request id");
        final int kind;
        final String sha;
        int slice = -1;
        if (key.startsWith("manifest-") && key.endsWith(".json")) {
            kind = 0;
            sha = key.substring(9, key.length() - 5);
        } else if (key.startsWith("assets/")) {
            kind = 1;
            sha = key.substring(7);
        } else if (key.startsWith("archive/")) {
            kind = 2;
            String[] parts = key.split("/", -1);
            if (parts.length != 3 || !parts[2].matches("0|[1-9][0-9]?"))
                throw new IOException("Invalid pack archive slice");
            sha = parts[1];
            slice = Integer.parseInt(parts[2]);
            if (slice >= MAX_ARCHIVE_BYTES / ARCHIVE_SLICE_BYTES)
                throw new IOException("Invalid pack archive slice");
        } else if (key.startsWith("whole/")) {
            kind = 3;
            String[] parts = key.split("/", -1);
            if (parts.length != 3 || !parts[2].matches("0|[1-9][0-9]?"))
                throw new IOException("Invalid whole pack ZIP slice");
            sha = parts[1];
            slice = Integer.parseInt(parts[2]);
            if (slice >= MAX_WHOLE_ZIP_BYTES / ARCHIVE_SLICE_BYTES)
                throw new IOException("Invalid whole pack ZIP slice");
        } else throw new IOException("Unknown pack object");
        if (!sha.matches("[0-9a-f]{64}")) throw new IOException("Invalid pack object digest");
        return new Request(id, kind, HEX.parseHex(sha), slice);
    }

    /** Accept at most one advertised object. Existing PackCache verifies length and digest. */
    static final class Assembly {
        private final Request request;
        private byte[] bytes;
        private int offset;
        private boolean finished;

        Assembly(Request request) {
            this.request = request;
        }

        byte[] append(byte[] frame) throws IOException {
            if (finished || frame.length < HEADER_BYTES || frame.length > FRAME_BYTES)
                throw new IOException("Invalid pack frame length");
            var payload = ByteBuffer.wrap(frame);
            if (payload.getInt() != request.id()) throw new IOException("Unexpected pack request id");
            int total = payload.getInt();
            int start = payload.getInt();
            int size = payload.remaining();
            if (total == -1 && start == 0 && size == 0)
                throw new IOException("Server could not serve the required pack object");
            if (total < 0 || total > request.limit() || start != offset || size > total - offset
                    || (size == 0 && total != 0) || (bytes != null && total != bytes.length))
                throw new IOException("Invalid pack frame bounds or sequence");
            if (bytes == null) bytes = new byte[total];
            payload.get(bytes, offset, size);
            offset += size;
            finished = offset == bytes.length;
            return finished ? bytes : null;
        }
    }
}
