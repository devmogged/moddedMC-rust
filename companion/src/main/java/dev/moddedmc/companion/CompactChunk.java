package dev.moddedmc.companion;

import io.netty.buffer.ByteBuf;
import io.netty.buffer.Unpooled;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.List;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData;
import net.minecraft.network.protocol.game.ClientboundLevelChunkWithLightPacket;
import net.minecraft.network.protocol.game.ClientboundLightUpdatePacketData;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.util.SimpleBitStorage;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.Heightmap;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Decoder for {@code moddedmc:compact_chunk} v4 batches ({@link Protocol#COMPACT_CHUNKS}).
 * Reconstructs each chunk into a standard {@link ClientboundLevelChunkWithLightPacket} and
 * dispatches it through the active {@code ClientPacketListener}.
 */
final class CompactChunk {
    private static final Logger LOGGER = LoggerFactory.getLogger("moddedmc-companion");
    private static final int VERSION_V4 = 4;
    private static final int VERSION_V5 = 5;
    private static final int BIOME_REPEAT_TAG = 0xFF;
    private static final int SECTION_VOLUME = 4096;

    private static final int NUM_CTX = 106;
    private static final int CTX_LIT2_BASE = 64;
    private static final int CTX_LIT3_BASE = 66;
    private static final int CTX_LIT_BASE = 68;
    private static final int CTX_LIGHT_ZERO_BASE = 70;
    private static final int CTX_LIGHT_NZ_BASE = 102;
    private static final int MAX_ARITY = 16;

    private static final Heightmap.Types[] CLIENT_HEIGHTMAPS = {
        Heightmap.Types.WORLD_SURFACE,
        Heightmap.Types.MOTION_BLOCKING,
        Heightmap.Types.MOTION_BLOCKING_NO_LEAVES,
    };

    private CompactChunk() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            var listener = client.getConnection();
            var level = client.level;
            if (!Companion.canUseCompactChunks() || listener == null || level == null) {
                return;
            }
            try {
                var decoded = decodeBatch(packet.bytes(), CompactChunk::minecraftLightProps);
                var registryAccess = level.registryAccess();
                for (var chunk : decoded) {
                    var vanilla = buildVanillaPacket(chunk, registryAccess);
                    listener.handleLevelChunkWithLight(vanilla);
                }
            } catch (Exception e) {
                LOGGER.error("Failed to decode moddedmc:compact_chunk batch", e);
            }
        });
    }

    @FunctionalInterface
    interface LightProps {
        /** Returns {@code (emission << 8) | opacity} for a vanilla block state ID. */
        int pack(int stateId);
    }

    private static int minecraftLightProps(int stateId) {
        if (stateId == 0) {
            return 0;
        }
        BlockState state = Block.stateById(stateId);
        return ((state.getLightEmission() & 0xFF) << 8) | (state.getLightDampening() & 0xFF);
    }

    record DecodedSection(
            boolean uniform,
            int uniformState,
            int bitsPerEntry,
            int[] palette,
            int[] denseStates,
            byte[] biomeWireNoLen) {}

    record DecodedChunk(
            int x,
            int z,
            List<DecodedSection> sections,
            byte[] blockEntitiesWire,
            BitSet skyMask,
            BitSet blockMask,
            BitSet emptySkyMask,
            BitSet emptyBlockMask,
            List<byte[]> skyUpdates,
            List<byte[]> blockUpdates) {}

    static List<DecodedChunk> decodeBatch(byte[] payload, LightProps lightProps) {
        FriendlyByteBuf in = new FriendlyByteBuf(Unpooled.wrappedBuffer(payload));
        try {
            int version = in.readUnsignedByte();
            if (version != VERSION_V4 && version != VERSION_V5) {
                throw new IllegalArgumentException("Unsupported compact_chunk version: " + version);
            }
            int chunkCount = readBoundedVarInt(in, 256);
            int dictLen = readBoundedVarInt(in, 65_536);
            int[] dict = new int[dictLen];
            for (int i = 0; i < dictLen; i++) {
                dict[i] = in.readVarInt();
            }

            // Pass 1: parse chunk headers (blocks, biomes, block entities)
            var headers = new ArrayList<ParsedChunkHeader>(chunkCount);
            for (int ci = 0; ci < chunkCount; ci++) {
                int x = in.readInt();
                int z = in.readInt();
                int numSections = in.readUnsignedByte();
                if (numSections > 24) {
                    throw new IllegalArgumentException("compact_chunk section count > 24: " + numSections);
                }
                var secHeaders = new ArrayList<ParsedSectionHeader>(numSections);
                byte[] prevBiomeNoLen = null;
                for (int si = 0; si < numSections; si++) {
                    int mode = in.readUnsignedByte();
                    ParsedSectionHeader sh;
                    if (mode == 0) {
                        int dIdx = readBoundedVarInt(in, dictLen - 1);
                        sh = new ParsedSectionHeader(0, 0, new int[] {dict[dIdx]}, new int[] {dIdx}, null, null);
                    } else if (mode == 1) {
                        int bits = in.readUnsignedByte();
                        int palLen = readBoundedVarInt(in, 256);
                        int[] pal = new int[palLen];
                        int[] dictIds = new int[palLen];
                        for (int pi = 0; pi < palLen; pi++) {
                            int dIdx = readBoundedVarInt(in, dictLen - 1);
                            pal[pi] = dict[dIdx];
                            dictIds[pi] = dIdx;
                        }
                        sh = new ParsedSectionHeader(1, bits, pal, dictIds, null, null);
                    } else if (mode == 2) {
                        int bits = in.readUnsignedByte();
                        if (bits < 1 || bits > 16) {
                            throw new IllegalArgumentException("Invalid compact_chunk mode-2 block width: " + bits);
                        }
                        int palLen = readBoundedVarInt(in, 4096);
                        int[] pal = new int[palLen];
                        for (int pi = 0; pi < palLen; pi++) {
                            pal[pi] = in.readVarInt();
                        }
                        int perLong = 64 / bits;
                        int expectedLongs = (SECTION_VOLUME + perLong - 1) / perLong;
                        int packedLen = readBoundedVarInt(in, 4096);
                        if (packedLen != expectedLongs) {
                            throw new IllegalArgumentException(
                                    "compact_chunk mode-2 packed length " + packedLen + " != expected " + expectedLongs);
                        }
                        long[] packed = new long[packedLen];
                        for (int wi = 0; wi < packedLen; wi++) {
                            packed[wi] = in.readLong();
                        }
                        sh = new ParsedSectionHeader(2, bits, pal, null, packed, null);
                    } else {
                        throw new IllegalArgumentException("Invalid compact_chunk block mode: " + mode);
                    }

                    byte[] biomeNoLen = readBiomeWireWithoutLen(in, prevBiomeNoLen);
                    prevBiomeNoLen = biomeNoLen;
                    secHeaders.add(new ParsedSectionHeader(sh.mode, sh.bits, sh.palette, sh.dictIndices, sh.packedLongs, biomeNoLen));
                }

                // Block entities wire slice (exact vanilla format)
                int beStart = in.readerIndex();
                int beCount = readBoundedVarInt(in, 65_536);
                for (int bi = 0; bi < beCount; bi++) {
                    in.readUnsignedByte();
                    in.readShort();
                    in.readVarInt();
                    in.readNbt(NbtAccounter.unlimitedHeap());
                }
                int beEnd = in.readerIndex();
                byte[] beWire = new byte[beEnd - beStart];
                System.arraycopy(payload, beStart, beWire, 0, beWire.length);
                headers.add(new ParsedChunkHeader(x, z, secHeaders, beWire));
            }

            // Light headers for all chunks
            var lightHeaders = new ArrayList<ParsedLightHeader>(chunkCount);
            for (int ci = 0; ci < chunkCount; ci++) {
                int numLight = in.readUnsignedByte();
                int[] skyModes = new int[numLight];
                byte[] skyUniform = new byte[numLight];
                for (int si = 0; si < numLight; si++) {
                    int m = in.readUnsignedByte();
                    skyModes[si] = m;
                    if (m == 1) {
                        skyUniform[si] = in.readByte();
                    } else if (m > 4) {
                        throw new IllegalArgumentException("Invalid sky light mode: " + m);
                    }
                }
                int[] blkModes = new int[numLight];
                byte[] blkUniform = new byte[numLight];
                for (int si = 0; si < numLight; si++) {
                    int m = in.readUnsignedByte();
                    blkModes[si] = m;
                    if (m == 1) {
                        blkUniform[si] = in.readByte();
                    } else if (m > 4) {
                        throw new IllegalArgumentException("Invalid block light mode: " + m);
                    }
                }
                lightHeaders.add(new ParsedLightHeader(numLight, skyModes, skyUniform, blkModes, blkUniform));
            }

            int escapesLen = readBoundedVarInt(in, 4 * 1024 * 1024);
            byte[] escapes = new byte[escapesLen];
            in.readBytes(escapes);
            int rcLen = readBoundedVarInt(in, 16 * 1024 * 1024);
            if (rcLen < 4) {
                throw new IllegalArgumentException("compact_chunk range-coded stream shorter than 4-byte seed: " + rcLen);
            }
            byte[] rcBytes = new byte[rcLen];
            in.readBytes(rcBytes);

            // Pass 2: range-decode block sections first (matching encoder order)
            boolean isV5 = version == VERSION_V5;
            var rc = isV5 ? null : new RangeDecoder(rcBytes);
            var decV5 = isV5 ? new CompactChunkV5.BinRangeDecoder(rcBytes) : null;
            var blockModelsV5 = isV5 ? new CompactChunkV5.BlockModels() : null;
            var lightModelsV5 = isV5 ? new CompactChunkV5.LightModels() : null;
            int[] aboveOfV5 = isV5 ? new int[dictLen] : null;
            int[] dictToLocalV5 = isV5 ? new int[dictLen] : null;
            if (isV5) {
                java.util.Arrays.fill(aboveOfV5, -1);
                java.util.Arrays.fill(dictToLocalV5, -1);
            }
            int[] escapePos = new int[] {0};
            int[] mtf = new int[256];
            var allDecodedSections = new ArrayList<List<DecodedSection>>(chunkCount);
            int[] prevTopV5 = isV5 ? new int[256] : null;
            for (int ci = 0; ci < chunkCount; ci++) {
                var ch = headers.get(ci);
                var decodedSecs = new ArrayList<DecodedSection>(ch.sections.size());
                if (isV5) {
                    java.util.Arrays.fill(prevTopV5, -1);
                }
                for (var sh : ch.sections) {
                    if (sh.mode == 0) {
                        if (isV5) {
                            java.util.Arrays.fill(prevTopV5, sh.dictIndices[0]);
                        }
                        decodedSecs.add(new DecodedSection(true, sh.palette[0], 0, null, null, sh.biomeNoLen));
                    } else if (sh.mode == 1) {
                        int[] indices = isV5
                                ? CompactChunkV5.decodeBlockSection(
                                        sh.palette.length,
                                        sh.dictIndices,
                                        prevTopV5,
                                        aboveOfV5,
                                        dictToLocalV5,
                                        blockModelsV5,
                                        decV5,
                                        escapes,
                                        escapePos,
                                        mtf)
                                : decodeBlockSection(sh.palette.length, rc, escapes, escapePos, mtf);
                        int[] states = new int[SECTION_VOLUME];
                        for (int i = 0; i < SECTION_VOLUME; i++) {
                            states[i] = sh.palette[indices[i]];
                        }
                        decodedSecs.add(new DecodedSection(false, 0, sh.bits, sh.palette, states, sh.biomeNoLen));
                    } else {
                        if (isV5) {
                            java.util.Arrays.fill(prevTopV5, -1);
                        }
                        int[] states = unpackLongs(sh.packedLongs, SECTION_VOLUME, sh.bits);
                        if (sh.palette.length > 0) {
                            for (int i = 0; i < SECTION_VOLUME; i++) {
                                int idx = states[i];
                                if (idx < 0 || idx >= sh.palette.length) {
                                    throw new IllegalArgumentException(
                                            "compact_chunk mode-2 palette index " + idx + " out of bounds " + sh.palette.length);
                                }
                                states[i] = sh.palette[idx];
                            }
                        }
                        decodedSecs.add(new DecodedSection(false, 0, sh.bits, sh.palette, states, sh.biomeNoLen));
                    }
                }
                allDecodedSections.add(decodedSecs);
            }

            // Pass 3: reconstruct sky & block light using BFS predictions + range decoder
            var result = new ArrayList<DecodedChunk>(chunkCount);
            byte[] nibs = new byte[SECTION_VOLUME];
            byte[] res = new byte[SECTION_VOLUME];
            for (int ci = 0; ci < chunkCount; ci++) {
                var ch = headers.get(ci);
                var secs = allDecodedSections.get(ci);
                var lh = lightHeaders.get(ci);
                int numBlockSecs = secs.size();
                byte[][] preds = computeChunkLightPredictions(secs, lightProps);
                byte[] baseSky = preds[0];
                byte[] baseBlk = preds[1];

                var skyMask = new BitSet();
                var emptySkyMask = new BitSet();
                var blockMask = new BitSet();
                var emptyBlockMask = new BitSet();
                var skyUpdates = new ArrayList<byte[]>();
                var blockUpdates = new ArrayList<byte[]>();

                emptySkyMask.set(0);
                emptyBlockMask.set(0);
                emptySkyMask.set(lh.numSections + 1);
                emptyBlockMask.set(lh.numSections + 1);

                for (int si = 0; si < lh.numSections; si++) {
                    int bit = si + 1;
                    int m = lh.skyModes[si];
                    if (m == 0) {
                        emptySkyMask.set(bit);
                    } else if (m == 1) {
                        byte fill = lh.skyUniform[si];
                        if (fill == 0) {
                            emptySkyMask.set(bit);
                        } else {
                            skyMask.set(bit);
                            byte[] arr = new byte[2048];
                            java.util.Arrays.fill(arr, fill);
                            skyUpdates.add(arr);
                        }
                    } else if (m == 2) {
                        if (isV5) { lightModelsV5.decodeNibbles(nibs, true, decV5); } else { decodeLightNibbles(nibs, true, rc); }
                        skyMask.set(bit);
                        skyUpdates.add(packNibbles(nibs));
                    } else if (m == 3) {
                        skyMask.set(bit);
                        skyUpdates.add(packSlice(baseSky, si << 12));
                    } else { // m == 4
                        if (isV5) { lightModelsV5.decodeResidual(res, true, decV5); } else { decodeLightResidual(res, true, rc); }
                        int base = si << 12;
                        for (int i = 0; i < SECTION_VOLUME; i++) {
                            nibs[i] = (byte) ((baseSky[base + i] + res[i]) & 0xF);
                        }
                        skyMask.set(bit);
                        skyUpdates.add(packNibbles(nibs));
                    }
                }

                for (int si = 0; si < lh.numSections; si++) {
                    int bit = si + 1;
                    int m = lh.blkModes[si];
                    if (m == 0) {
                        emptyBlockMask.set(bit);
                    } else if (m == 1) {
                        byte fill = lh.blkUniform[si];
                        if (fill == 0) {
                            emptyBlockMask.set(bit);
                        } else {
                            blockMask.set(bit);
                            byte[] arr = new byte[2048];
                            java.util.Arrays.fill(arr, fill);
                            blockUpdates.add(arr);
                        }
                    } else if (m == 2) {
                        if (isV5) { lightModelsV5.decodeNibbles(nibs, false, decV5); } else { decodeLightNibbles(nibs, false, rc); }
                        blockMask.set(bit);
                        blockUpdates.add(packNibbles(nibs));
                    } else if (m == 3) {
                        if (si < numBlockSecs) {
                            blockMask.set(bit);
                            blockUpdates.add(packSlice(baseBlk, si << 12));
                        } else {
                            emptyBlockMask.set(bit);
                        }
                    } else { // m == 4
                        if (isV5) { lightModelsV5.decodeResidual(res, false, decV5); } else { decodeLightResidual(res, false, rc); }
                        int base = si << 12;
                        for (int i = 0; i < SECTION_VOLUME; i++) {
                            nibs[i] = (byte) ((baseBlk[base + i] + res[i]) & 0xF);
                        }
                        blockMask.set(bit);
                        blockUpdates.add(packNibbles(nibs));
                    }
                }

                result.add(new DecodedChunk(
                        ch.x, ch.z, secs, ch.blockEntitiesWire,
                        skyMask, blockMask, emptySkyMask, emptyBlockMask,
                        skyUpdates, blockUpdates));
            }
            return result;
        } finally {
            in.release();
        }
    }

    private static ClientboundLevelChunkWithLightPacket buildVanillaPacket(
            DecodedChunk chunk, net.minecraft.core.RegistryAccess registryAccess) {
        int numSections = chunk.sections.size();
        int height = numSections * 16;
        int hmBits = Mth.ceillog2(height + 1);
        SimpleBitStorage[] hmStorage = new SimpleBitStorage[CLIENT_HEIGHTMAPS.length];
        for (int h = 0; h < CLIENT_HEIGHTMAPS.length; h++) {
            hmStorage[h] = new SimpleBitStorage(hmBits, 256);
        }

        // Compute top-down client heightmaps
        boolean[] done = new boolean[256 * CLIENT_HEIGHTMAPS.length];
        int remaining = 256 * CLIENT_HEIGHTMAPS.length;
        for (int si = numSections - 1; si >= 0 && remaining > 0; si--) {
            var sec = chunk.sections.get(si);
            if (sec.uniform) {
                BlockState st = Block.stateById(sec.uniformState);
                int topY = (si << 4) + 15 + 1;
                for (int h = 0; h < CLIENT_HEIGHTMAPS.length; h++) {
                    if (CLIENT_HEIGHTMAPS[h].isOpaque().test(st)) {
                        int base = h * 256;
                        for (int xz = 0; xz < 256; xz++) {
                            if (!done[base + xz]) {
                                done[base + xz] = true;
                                hmStorage[h].set(xz, topY);
                                remaining--;
                            }
                        }
                    }
                }
            } else {
                for (int ly = 15; ly >= 0 && remaining > 0; ly--) {
                    int yVal = (si << 4) + ly + 1;
                    int yOff = ly << 8;
                    for (int xz = 0; xz < 256; xz++) {
                        int stId = sec.denseStates[yOff | xz];
                        if (stId == 0) {
                            continue;
                        }
                        BlockState st = Block.stateById(stId);
                        for (int h = 0; h < CLIENT_HEIGHTMAPS.length; h++) {
                            int key = h * 256 + xz;
                            if (!done[key] && CLIENT_HEIGHTMAPS[h].isOpaque().test(st)) {
                                done[key] = true;
                                hmStorage[h].set(xz, yVal);
                                remaining--;
                            }
                        }
                    }
                }
            }
        }

        // Serialize sections into vanilla MC 26.3 format (nonEmptyCount, fluidCount, blocks, biomes)
        ByteBuf secBufRaw = Unpooled.buffer(numSections * 1024);
        FriendlyByteBuf secBuf = new FriendlyByteBuf(secBufRaw);
        ByteBuf chunkBufRaw = Unpooled.buffer(numSections * 1024 + 1024);
        try {
            for (var sec : chunk.sections) {
                if (sec.uniform) {
                    BlockState st = sec.uniformState == 0 ? Blocks.AIR.defaultBlockState() : Block.stateById(sec.uniformState);
                    short nonEmpty = st.isAir() ? 0 : (short) SECTION_VOLUME;
                    short fluids = st.getFluidState().isEmpty() ? 0 : (short) SECTION_VOLUME;
                    secBuf.writeShort(nonEmpty);
                    secBuf.writeShort(fluids);
                    secBuf.writeByte(0);
                    secBuf.writeVarInt(sec.uniformState);
                } else {
                    int nonEmpty = 0;
                    int fluids = 0;
                    for (int i = 0; i < SECTION_VOLUME; i++) {
                        int id = sec.denseStates[i];
                        if (id != 0) {
                            BlockState st = Block.stateById(id);
                            if (!st.isAir()) {
                                nonEmpty++;
                            }
                            if (!st.getFluidState().isEmpty()) {
                                fluids++;
                            }
                        }
                    }
                    secBuf.writeShort((short) nonEmpty);
                    secBuf.writeShort((short) fluids);
                    writeBlockPalettedContainer(secBuf, sec);
                }
                secBuf.writeBytes(sec.biomeWireNoLen);
            }

            RegistryFriendlyByteBuf chunkBuf = new RegistryFriendlyByteBuf(chunkBufRaw, registryAccess);
            // Heightmaps map
            chunkBuf.writeVarInt(CLIENT_HEIGHTMAPS.length);
            for (int h = 0; h < CLIENT_HEIGHTMAPS.length; h++) {
                Heightmap.Types.STREAM_CODEC.encode(chunkBuf, CLIENT_HEIGHTMAPS[h]);
                chunkBuf.writeLongArray(hmStorage[h].getRaw());
            }
            // Section byte array
            int secBytesLen = secBufRaw.readableBytes();
            chunkBuf.writeVarInt(secBytesLen);
            chunkBuf.writeBytes(secBufRaw, 0, secBytesLen);
            // Block entities list (already in exact vanilla wire layout)
            chunkBuf.writeBytes(chunk.blockEntitiesWire);

            ClientboundLevelChunkPacketData chunkData = ClientboundLevelChunkPacketData.STREAM_CODEC.decode(chunkBuf);
            ClientboundLightUpdatePacketData lightData = new ClientboundLightUpdatePacketData(
                    chunk.skyMask, chunk.blockMask, chunk.emptySkyMask, chunk.emptyBlockMask,
                    chunk.skyUpdates, chunk.blockUpdates);
            return new ClientboundLevelChunkWithLightPacket(chunk.x, chunk.z, chunkData, lightData);
        } finally {
            secBufRaw.release();
            chunkBufRaw.release();
        }
    }

    private static void writeBlockPalettedContainer(FriendlyByteBuf out, DecodedSection sec) {
        if (sec.palette != null && sec.palette.length > 0 && sec.bitsPerEntry <= 8) {
            int bits = Math.max(4, sec.bitsPerEntry);
            out.writeByte(bits);
            out.writeVarInt(sec.palette.length);
            // Build reverse lookup (palette.length <= 256)
            for (int id : sec.palette) {
                out.writeVarInt(id);
            }
            int perLong = 64 / bits;
            int numLongs = (SECTION_VOLUME + perLong - 1) / perLong;
            int idx = 0;
            for (int l = 0; l < numLongs; l++) {
                long acc = 0L;
                for (int k = 0; k < perLong && idx < SECTION_VOLUME; k++, idx++) {
                    int stateId = sec.denseStates[idx];
                    int palIdx = 0;
                    for (int p = 0; p < sec.palette.length; p++) {
                        if (sec.palette[p] == stateId) {
                            palIdx = p;
                            break;
                        }
                    }
                    acc |= ((long) palIdx) << (k * bits);
                }
                out.writeLong(acc);
            }
        } else {
            int bits = Math.max(15, sec.bitsPerEntry);
            out.writeByte(bits);
            int perLong = 64 / bits;
            int numLongs = (SECTION_VOLUME + perLong - 1) / perLong;
            int idx = 0;
            for (int l = 0; l < numLongs; l++) {
                long acc = 0L;
                for (int k = 0; k < perLong && idx < SECTION_VOLUME; k++, idx++) {
                    acc |= ((long) sec.denseStates[idx]) << (k * bits);
                }
                out.writeLong(acc);
            }
        }
    }

    private static byte[] readBiomeWireWithoutLen(FriendlyByteBuf in, byte[] prev) {
        int tag = in.readUnsignedByte();
        if (tag == BIOME_REPEAT_TAG) {
            if (prev == null) {
                throw new IllegalArgumentException("compact_chunk biome repeat on section 0");
            }
            return prev;
        }
        ByteBuf outRaw = Unpooled.buffer(64);
        FriendlyByteBuf out = new FriendlyByteBuf(outRaw);
        try {
            out.writeByte(tag);
            if (tag == 0) {
                out.writeVarInt(in.readVarInt());
            } else if (tag <= 3) {
                int palLen = readBoundedVarInt(in, 1 << tag);
                out.writeVarInt(palLen);
                for (int i = 0; i < palLen; i++) {
                    out.writeVarInt(in.readVarInt());
                }
                int packedLen = readBoundedVarInt(in, 64);
                for (int i = 0; i < packedLen; i++) {
                    out.writeLong(in.readLong());
                }
            } else if (tag <= 16) {
                int packedLen = readBoundedVarInt(in, 64);
                for (int i = 0; i < packedLen; i++) {
                    out.writeLong(in.readLong());
                }
            } else {
                throw new IllegalArgumentException("Invalid compact_chunk biome width: " + tag);
            }
            byte[] result = new byte[outRaw.readableBytes()];
            outRaw.readBytes(result);
            return result;
        } finally {
            outRaw.release();
        }
    }

    private static int readBoundedVarInt(FriendlyByteBuf in, int max) {
        int value = in.readVarInt();
        if (value < 0 || value > max) {
            throw new IllegalArgumentException("compact_chunk varint " + value + " outside 0.." + max);
        }
        return value;
    }

    private static int[] unpackLongs(long[] longs, int count, int bits) {
        int perLong = 64 / bits;
        long mask = (1L << bits) - 1L;
        int[] out = new int[count];
        int idx = 0;
        for (long raw : longs) {
            long val = raw;
            for (int k = 0; k < perLong && idx < count; k++) {
                out[idx++] = (int) (val & mask);
                val >>>= bits;
            }
        }
        return out;
    }

    private static byte[] packNibbles(byte[] nibs) {
        byte[] out = new byte[2048];
        for (int i = 0; i < 2048; i++) {
            out[i] = (byte) ((nibs[i * 2] & 0xF) | ((nibs[i * 2 + 1] & 0xF) << 4));
        }
        return out;
    }

    private static byte[] packSlice(byte[] nibs, int base) {
        byte[] out = new byte[2048];
        for (int i = 0; i < 2048; i++) {
            out[i] = (byte) ((nibs[base + i * 2] & 0xF) | ((nibs[base + i * 2 + 1] & 0xF) << 4));
        }
        return out;
    }

    private static int ctxArity(int ctx) {
        if (ctx < 32) return 2;
        if (ctx < 56) return 3;
        if (ctx < 64) return 4;
        if (ctx < 66) return 2;
        if (ctx < 68) return 3;
        if (ctx < 70) return 16;
        if (ctx < 102) return 2;
        return 15;
    }

    static final class RangeModel {
        final int[][] freqs = new int[NUM_CTX][MAX_ARITY];
        final int[] totals = new int[NUM_CTX];

        RangeModel() {
            for (int ctx = 0; ctx < NUM_CTX; ctx++) {
                int a = ctxArity(ctx);
                for (int s = 0; s < a; s++) {
                    freqs[ctx][s] = 1;
                }
                if ((ctx >= 8 && ctx < 32) || (ctx >= CTX_LIGHT_ZERO_BASE && ctx < CTX_LIGHT_NZ_BASE)) {
                    freqs[ctx][0] = 16;
                    totals[ctx] = 17;
                } else {
                    totals[ctx] = a;
                }
            }
        }

        void update(int ctx, int sym) {
            freqs[ctx][sym] += 16;
            totals[ctx] += 16;
            if (totals[ctx] > 16_000) {
                int a = ctxArity(ctx);
                int sum = 0;
                for (int s = 0; s < a; s++) {
                    freqs[ctx][s] = (freqs[ctx][s] + 1) >> 1;
                    sum += freqs[ctx][s];
                }
                totals[ctx] = sum;
            }
        }
    }

    static final class RangeDecoder {
        private final byte[] data;
        private int pos;
        private long range = 0xFFFF_FFFFL;
        private long code = 0L;
        private final RangeModel model = new RangeModel();

        RangeDecoder(byte[] data) {
            this.data = data;
            for (int i = 0; i < 4; i++) {
                code = ((code << 8) | nextByte()) & 0xFFFF_FFFFL;
            }
        }

        private int nextByte() {
            return pos < data.length ? (data[pos++] & 0xFF) : 0;
        }

        int decode(int ctx) {
            long tot = model.totals[ctx];
            long step = range / tot;
            long target = Math.min(code / step, tot - 1);
            long cum = 0;
            int sym = 0;
            int a = ctxArity(ctx);
            int[] fRow = model.freqs[ctx];
            while (sym + 1 < a) {
                long f = fRow[sym];
                if (cum + f > target) {
                    break;
                }
                cum += f;
                sym++;
            }
            code = (code - cum * step) & 0xFFFF_FFFFL;
            range = (fRow[sym] * step) & 0xFFFF_FFFFL;
            while (range < 0x0100_0000L) {
                range = (range << 8) & 0xFFFF_FFFFL;
                code = ((code << 8) | nextByte()) & 0xFFFF_FFFFL;
            }
            model.update(ctx, sym);
            return sym;
        }
    }

    private static int[] decodeBlockSection(
            int paletteLen, RangeDecoder rc, byte[] escapes, int[] escapePos, int[] mtf) {
        for (int i = 0; i < paletteLen; i++) {
            mtf[i] = i;
        }
        int[] vals = new int[SECTION_VOLUME];
        byte[] isLit = new byte[SECTION_VOLUME];
        int run = 0;
        int prevRankNz = 0;

        for (int i = 0; i < SECTION_VOLUME; i++) {
            int x = i & 15;
            int z = (i >> 4) & 15;
            int y = i >> 8;
            int l = x > 0 ? vals[i - 1] : -1;
            int b = z > 0 ? vals[i - 16] : -1;
            int d = y > 0 ? vals[i - 256] : -1;
            int pl = x > 0 ? isLit[i - 1] : 0;
            int pz = z > 0 ? isLit[i - 16] : 0;
            int py = y > 0 ? isLit[i - 256] : 0;
            int sub = pl | (pz << 1) | (py << 2);

            int val;
            if (l == b && l == d) {
                int rb = run == 0 ? 0 : (run == 1 ? 1 : (run <= 7 ? 2 : 3));
                int sym = rc.decode(sub | (rb << 3));
                if (sym == 0) {
                    run++;
                    val = l;
                } else {
                    isLit[i] = 1;
                    run = 0;
                    val = -1;
                }
            } else if (l == b) {
                run = 0;
                int sym = rc.decode(32 + sub);
                if (sym == 0) val = l;
                else if (sym == 1) val = d;
                else { isLit[i] = 1; val = -1; }
            } else if (l == d) {
                run = 0;
                int sym = rc.decode(40 + sub);
                if (sym == 0) val = l;
                else if (sym == 1) val = b;
                else { isLit[i] = 1; val = -1; }
            } else if (b == d) {
                run = 0;
                int sym = rc.decode(48 + sub);
                if (sym == 0) val = l;
                else if (sym == 1) val = b;
                else { isLit[i] = 1; val = -1; }
            } else {
                run = 0;
                int sym = rc.decode(56 + sub);
                if (sym == 0) val = l;
                else if (sym == 1) val = b;
                else if (sym == 2) val = d;
                else { isLit[i] = 1; val = -1; }
            }

            if (isLit[i] != 0) {
                int avail = 0;
                for (int p = 0; p < paletteLen; p++) {
                    int it = mtf[p];
                    if (it != l && it != b && it != d) {
                        avail++;
                    }
                }
                int adjRank;
                if (avail <= 1) {
                    adjRank = 0;
                } else {
                    if (avail == 2) {
                        adjRank = rc.decode(CTX_LIT2_BASE + prevRankNz);
                    } else if (avail == 3) {
                        adjRank = rc.decode(CTX_LIT3_BASE + prevRankNz);
                    } else {
                        int sym = rc.decode(CTX_LIT_BASE + prevRankNz);
                        if (sym < 15) {
                            adjRank = sym;
                        } else {
                            adjRank = escapes[escapePos[0]++] & 0xFF;
                        }
                    }
                    prevRankNz = adjRank != 0 ? 1 : 0;
                }
                int seen = 0;
                int rank = 0;
                int target = 0;
                for (int p = 0; p < paletteLen; p++) {
                    int it = mtf[p];
                    if (it == l || it == b || it == d) {
                        continue;
                    }
                    if (seen == adjRank) {
                        rank = p;
                        target = it;
                        break;
                    }
                    seen++;
                }
                if (rank > 0) {
                    System.arraycopy(mtf, 0, mtf, 1, rank);
                    mtf[0] = target;
                }
                vals[i] = target;
            } else {
                vals[i] = val;
            }
        }
        return vals;
    }

    private static void decodeLightNibbles(byte[] nibs, boolean sky, RangeDecoder rc) {
        int skyBit = sky ? 1 : 0;
        int zeroRun = 0;
        for (int step = 0; step < SECTION_VOLUME; step++) {
            int yScan = step >> 8;
            int y = sky ? (15 - yScan) : yScan;
            int z = (step >> 4) & 15;
            int x = step & 15;
            int i = (y << 8) | (z << 4) | x;
            int l;
            if (x > 0) {
                l = nibs[i - 1] & 0xF;
            } else if (z > 0) {
                l = nibs[i - 16] & 0xF;
            } else if (yScan > 0) {
                l = nibs[sky ? (i + 256) : (i - 256)] & 0xF;
            } else {
                l = 0;
            }
            int b = z > 0 ? (nibs[i - 16] & 0xF) : l;
            int d = yScan > 0 ? (nibs[sky ? (i + 256) : (i - 256)] & 0xF) : l;
            int allEq = (l == b && l == d) ? 1 : 0;
            int pred;
            if (allEq != 0) {
                pred = l;
            } else if (sky) {
                if (d == l || d == b) pred = d;
                else if (l == b) pred = l;
                else pred = d;
            } else {
                pred = Math.max(0, Math.max(l, Math.max(b, d)) - 1);
            }
            int rb = zeroRun == 0 ? 0 : (zeroRun <= 3 ? 1 : (zeroRun <= 15 ? 2 : 3));
            int extreme = (pred == 0 || pred == 15) ? 1 : 0;
            int zctx = CTX_LIGHT_ZERO_BASE | (skyBit << 4) | (allEq << 3) | (extreme << 2) | rb;
            int delta;
            if (rc.decode(zctx) == 0) {
                delta = 0;
                zeroRun++;
            } else {
                delta = rc.decode(CTX_LIGHT_NZ_BASE | (skyBit << 1) | allEq) + 1;
                zeroRun = 0;
            }
            nibs[i] = (byte) ((pred + delta) & 0xF);
        }
    }

    private static void decodeLightResidual(byte[] res, boolean sky, RangeDecoder rc) {
        int skyBit = sky ? 1 : 0;
        int zeroRun = 0;
        for (int step = 0; step < SECTION_VOLUME; step++) {
            int yScan = step >> 8;
            int y = sky ? (15 - yScan) : yScan;
            int z = (step >> 4) & 15;
            int x = step & 15;
            int i = (y << 8) | (z << 4) | x;
            int prevNz = ((x > 0 && res[i - 1] != 0)
                    || (z > 0 && res[i - 16] != 0)
                    || (yScan > 0 && res[sky ? (i + 256) : (i - 256)] != 0)) ? 1 : 0;
            int border = (x == 0 || x == 15 || z == 0 || z == 15) ? 1 : 0;
            int rb = zeroRun == 0 ? 0 : (zeroRun <= 3 ? 1 : (zeroRun <= 15 ? 2 : 3));
            int zctx = CTX_LIGHT_ZERO_BASE | (skyBit << 4) | (prevNz << 3) | (border << 2) | rb;
            if (rc.decode(zctx) == 0) {
                res[i] = 0;
                zeroRun++;
            } else {
                res[i] = (byte) (rc.decode(CTX_LIGHT_NZ_BASE | (skyBit << 1) | prevNz) + 1);
                zeroRun = 0;
            }
        }
    }

    static byte[][] computeChunkLightPredictions(List<DecodedSection> sections, LightProps props) {
        int n = sections.size();
        int total = n << 12;
        int height = n << 4;
        byte[] op = new byte[total];
        byte[] blk = new byte[total];
        boolean anyEmissive = false;
        for (int s = 0; s < n; s++) {
            int base = s << 12;
            var sec = sections.get(s);
            if (sec.uniform) {
                if (sec.uniformState != 0) {
                    int packed = props.pack(sec.uniformState);
                    int o = packed & 0xFF;
                    int e = (packed >>> 8) & 0xFF;
                    if (o != 0) {
                        java.util.Arrays.fill(op, base, base + SECTION_VOLUME, (byte) o);
                    }
                    if (e != 0) {
                        java.util.Arrays.fill(blk, base, base + SECTION_VOLUME, (byte) e);
                        anyEmissive = true;
                    }
                }
            } else {
                for (int i = 0; i < SECTION_VOLUME; i++) {
                    int id = sec.denseStates[i];
                    if (id != 0) {
                        int packed = props.pack(id);
                        int o = packed & 0xFF;
                        int e = (packed >>> 8) & 0xFF;
                        if (o != 0) {
                            op[base + i] = (byte) o;
                        }
                        if (e != 0) {
                            blk[base + i] = (byte) e;
                            anyEmissive = true;
                        }
                    }
                }
            }
        }

        byte[] sky = new byte[total];
        int[] colLit = new int[256];
        java.util.Arrays.fill(colLit, 15);
        for (int s = n - 1; s >= 0; s--) {
            int baseS = s << 12;
            for (int y = 15; y >= 0; y--) {
                int row = baseS | (y << 8);
                for (int xz = 0; xz < 256; xz++) {
                    int o = op[row | xz] & 0xFF;
                    if (o > 0) {
                        colLit[xz] = Math.max(0, colLit[xz] - o);
                    }
                    sky[row | xz] = (byte) colLit[xz];
                }
            }
        }
        propagateLightBfs(sky, op, height);
        if (anyEmissive) {
            propagateLightBfs(blk, op, height);
        }
        return new byte[][] {sky, blk};
    }

    private static void propagateLightBfs(byte[] light, byte[] op, int height) {
        int total = height << 8;
        IntQueue[] buckets = new IntQueue[16];
        for (int i = 0; i < 16; i++) {
            buckets[i] = new IntQueue();
        }
        for (int idx = 0; idx < total; idx++) {
            int lvl = light[idx] & 0xFF;
            if (lvl < 2) {
                continue;
            }
            int x = idx & 15;
            int z = (idx >> 4) & 15;
            int y = idx >> 8;
            boolean hasLower = (x > 0 && (light[idx - 1] & 0xFF) + 1 < lvl)
                    || (x < 15 && (light[idx + 1] & 0xFF) + 1 < lvl)
                    || (z > 0 && (light[idx - 16] & 0xFF) + 1 < lvl)
                    || (z < 15 && (light[idx + 16] & 0xFF) + 1 < lvl)
                    || (y > 0 && (light[idx - 256] & 0xFF) + 1 < lvl)
                    || (y + 1 < height && (light[idx + 256] & 0xFF) + 1 < lvl);
            if (hasLower) {
                buckets[lvl].push(idx);
            }
        }
        for (int lvl = 15; lvl >= 2; lvl--) {
            IntQueue q = buckets[lvl];
            for (int qi = 0; qi < q.size; qi++) {
                int idx = q.data[qi];
                if ((light[idx] & 0xFF) != lvl) {
                    continue;
                }
                int x = idx & 15;
                int z = (idx >> 4) & 15;
                int y = idx >> 8;
                if (x > 0) relax(idx - 1, lvl, light, op, buckets);
                if (x < 15) relax(idx + 1, lvl, light, op, buckets);
                if (z > 0) relax(idx - 16, lvl, light, op, buckets);
                if (z < 15) relax(idx + 16, lvl, light, op, buckets);
                if (y > 0) relax(idx - 256, lvl, light, op, buckets);
                if (y + 1 < height) relax(idx + 256, lvl, light, op, buckets);
            }
        }
    }

    private static void relax(int n, int lvl, byte[] light, byte[] op, IntQueue[] buckets) {
        int cost = Math.max(1, op[n] & 0xFF);
        if (lvl > cost) {
            int next = lvl - cost;
            if (next > (light[n] & 0xFF)) {
                light[n] = (byte) next;
                if (next >= 2) {
                    buckets[next].push(n);
                }
            }
        }
    }

    private static final class IntQueue {
        int[] data = new int[64];
        int size;

        void push(int v) {
            if (size == data.length) {
                data = java.util.Arrays.copyOf(data, data.length * 2);
            }
            data[size++] = v;
        }
    }

    private record ParsedSectionHeader(int mode, int bits, int[] palette, int[] dictIndices, long[] packedLongs, byte[] biomeNoLen) {}

    private record ParsedChunkHeader(int x, int z, List<ParsedSectionHeader> sections, byte[] blockEntitiesWire) {}

    private record ParsedLightHeader(int numSections, int[] skyModes, byte[] skyUniform, int[] blkModes, byte[] blkUniform) {}

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "compact_chunk"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });

        @Override
        public Type<Packet> type() {
            return TYPE;
        }
    }
}
