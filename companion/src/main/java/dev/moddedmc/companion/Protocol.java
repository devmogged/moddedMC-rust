package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.HexFormat;

final class Protocol {
    static final short VERSION = 1;
    static final int HASHED_ASSETS = 1;
    static final int PLAYER_ACTIONS = 2;
    static final int BLOCK_DISPLAY_USE = 4;
    static final int ZIP_ASSETS = 8;
    static final int PRE_USE_RAY = 16;
    static final int LOGICAL_SHAPES = 32;
    static final int CUSTOM_EFFECTS = 64;
    static final int LOGICAL_SHAPE_RUNS = 128;
    static final int DISPLAY_VISIBILITY_TAGS = 256;
    static final int EXTENDED_ENTITY_LEASES = 512;
    static final int COMPACT_CHUNKS = 0x0400;
    static final int STREAM_COMPRESSION = 0x0800;
    static final int COMPACT_ENTITY_ANIMATION = 0x1000;
    static final int LOGICAL_BLOCK_MODELS = 0x2000;
    static final int MOB_IDENTITY = 0x4000;
    static final int DISTANT_TERRAIN_LOD = 0x8000;
    static final int COMPACT_CHUNKS_V5 = 0x10000;
    static final int GAME_PACK_ASSETS = 0x20000;
    static final int MACHINE_RECIPES = 0x40000;
    static final int TYPED_MACHINE_RECIPES = 0x80000;
    static final int GAME_PACK_ARCHIVE_SLICES = 0x100000;
    static final int GAME_PACK_WHOLE_ZIP = 0x200000;
    static final int FLAGS = HASHED_ASSETS | PLAYER_ACTIONS | BLOCK_DISPLAY_USE | ZIP_ASSETS
            | PRE_USE_RAY | LOGICAL_SHAPES | CUSTOM_EFFECTS | LOGICAL_SHAPE_RUNS
            | DISPLAY_VISIBILITY_TAGS | EXTENDED_ENTITY_LEASES
            | COMPACT_CHUNKS | STREAM_COMPRESSION | COMPACT_ENTITY_ANIMATION
            | LOGICAL_BLOCK_MODELS | MOB_IDENTITY | DISTANT_TERRAIN_LOD | COMPACT_CHUNKS_V5
            | GAME_PACK_ASSETS | MACHINE_RECIPES | TYPED_MACHINE_RECIPES | GAME_PACK_ARCHIVE_SLICES
            | GAME_PACK_WHOLE_ZIP;
    static final int HEADER_SIZE = Short.BYTES + Integer.BYTES;

    static byte[] hello() {
        return ByteBuffer.allocate(HEADER_SIZE).putShort(VERSION).putInt(FLAGS).array();
    }

    static Answer answer(byte[] bytes) {
        if (bytes.length < HEADER_SIZE) return null;
        var data = ByteBuffer.wrap(bytes);
        if (data.getShort() != VERSION) return null;
        int flags = data.getInt() & FLAGS;
        boolean hashed = (flags & HASHED_ASSETS) != 0;
        boolean zipOnly = (flags & ZIP_ASSETS) != 0;
        boolean archiveSlices = (flags & GAME_PACK_ARCHIVE_SLICES) != 0;
        boolean game = (flags & GAME_PACK_ASSETS) != 0;
        boolean wholeZip = (flags & GAME_PACK_WHOLE_ZIP) != 0;
        if ((hashed && zipOnly) || (game && !hashed && !wholeZip)
                || (archiveSlices && (!game || !hashed))
                || (wholeZip && (!game || !zipOnly || hashed || archiveSlices))) return null;
        if (!hashed && !zipOnly) return new Answer(flags, null, 0, null);
        if (data.remaining() < (hashed ? 32 + 20 : 20) + (archiveSlices ? Integer.BYTES : 0)
                + (wholeZip ? 32 + Integer.BYTES : 0)) return null;
        byte[] manifest = hashed ? new byte[32] : null;
        byte[] zip = new byte[20];
        if (hashed) data.get(manifest);
        data.get(zip);
        int archiveBytes = archiveSlices ? data.getInt() : 0;
        if (archiveSlices && (archiveBytes <= 0 || archiveBytes > PackFrames.MAX_ARCHIVE_BYTES)) return null;
        var hex = HexFormat.of();
        WholeZipOffer whole = null;
        if (wholeZip) {
            byte[] wholeDigest = new byte[32];
            data.get(wholeDigest);
            int size = data.getInt();
            if (size <= 0 || size > PackFrames.MAX_WHOLE_ZIP_BYTES || data.hasRemaining()) return null;
            whole = new WholeZipOffer(hex.formatHex(wholeDigest), size);
        }
        return new Answer(flags, new Offer(hashed ? hex.formatHex(manifest) : null, hex.formatHex(zip)), archiveBytes, whole);
    }

    static byte[] rigBone(int entity, String bone, double x, double y, double z) {
        if (!bone.matches("[A-Za-z0-9_.:-]{1,64}")
                || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) return null;
        byte[] name = bone.getBytes(StandardCharsets.UTF_8);
        return ByteBuffer.allocate(7 + name.length + 24)
                .put((byte) VERSION).put((byte) 6).putInt(entity).put((byte) name.length)
                .put(name).putDouble(x).putDouble(y).putDouble(z).array();
    }

    record Answer(int flags, Offer offer, int archiveBytes, WholeZipOffer wholeZip) {}
    record WholeZipOffer(String sha256, int bytes) {}
    record Offer(String manifest, String zipSha1) {}
}
