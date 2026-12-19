package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

final class GamePackFetchTest {
    @TempDir Path dir;

    private static String digest(byte[] data) throws Exception {
        return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(data));
    }

    private static byte[] frame(int id, int total, int offset, byte[] data) {
        return ByteBuffer.allocate(PackFrames.HEADER_BYTES + data.length)
                .putInt(id).putInt(total).putInt(offset).put(data).array();
    }

    private static String manifest(String firstHash, int firstSize, String secondHash, int secondSize,
                                   String metaHash, int metaSize)
            throws Exception {
        return """
                {"pack_version":"%s","assets":[
                  {"path":"assets/test/first.json","sha256":"%s","size":%d},
                  {"path":"assets/test/second.json","sha256":"%s","size":%d},
                  {"path":"pack.mcmeta","sha256":"%s","size":%d}
                ]}
                """.formatted(firstHash, firstHash, firstSize, secondHash, secondSize, metaHash, metaSize);
    }

    @Test
    void cacheUsesConfigurationFramesAndOnlyRefetchesChangedBlobs() throws Exception {
        var a = "first asset".getBytes(StandardCharsets.UTF_8);
        var b = new byte[PackFrames.CHUNK_BYTES + 2];
        Arrays.fill(b, (byte) 14);
        var c = "changed second asset".getBytes(StandardCharsets.UTF_8);
        var aHash = digest(a);
        var bHash = digest(b);
        var cHash = digest(c);
        byte[] metadata = "{}".getBytes(StandardCharsets.UTF_8);
        String metaHash = digest(metadata);
        byte[] m1 = manifest(aHash, a.length, bHash, b.length, metaHash, metadata.length).getBytes(StandardCharsets.UTF_8);
        byte[] m2 = manifest(aHash, a.length, cHash, c.length, metaHash, metadata.length).getBytes(StandardCharsets.UTF_8);
        var m1Hash = digest(m1);
        var m2Hash = digest(m2);
        var source = Map.of(m1Hash, m1, m2Hash, m2, aHash, a, bHash, b, cHash, c, metaHash, metadata);
        var requests = new HashMap<String, Integer>();
        var current = new AtomicReference<GamePackFetch>();
        var peer = new Object();
        current.set(new GamePackFetch(peer, wire -> {
            assertEquals(PackFrames.REQUEST_BYTES, wire.length);
            var r = ByteBuffer.wrap(wire);
            int id = r.getInt();
            int kind = r.get();
            byte[] digest = new byte[32];
            r.get(digest);
            String hash = HexFormat.of().formatHex(digest);
            assertEquals(List.of(m1Hash, m2Hash).contains(hash) ? 0 : 1, kind);
            requests.merge(hash, 1, Integer::sum);
            byte[] object = source.get(hash);
            assertNotNull(object);
            for (int i = 0; i < object.length; i += PackFrames.CHUNK_BYTES) {
                int to = Math.min(object.length, i + PackFrames.CHUNK_BYTES);
                current.get().receive(frame(id, object.length, i, Arrays.copyOfRange(object, i, to)));
            }
        }));
        assertTrue(current.get().owns(peer));
        assertFalse(current.get().owns(new Object()));
        PackCache.Fetch transport = key -> current.get().fetch(key, TimeUnit.SECONDS.toNanos(2));
        PackCache.materialize(dir, m1Hash, transport);
        assertEquals(Map.of(m1Hash, 1, aHash, 1, bHash, 1, metaHash, 1), requests);
        requests.clear();
        PackCache.materialize(dir, m1Hash, transport);
        assertTrue(requests.isEmpty());
        PackCache.materialize(dir, m2Hash, transport);
        assertEquals(Map.of(m2Hash, 1, cHash, 1), requests);
    }

    @Test
    void aBadObjectDigestIsNotPublishedToTheCache() throws Exception {
        var good = "{}".getBytes(StandardCharsets.UTF_8);
        var goodHash = digest(good);
        byte[] manifest = ("""
                {"pack_version":"%s","assets":[{"path":"pack.mcmeta","sha256":"%s","size":%d}]}
                """.formatted(goodHash, goodHash, good.length)).getBytes(StandardCharsets.UTF_8);
        var manifestHash = digest(manifest);
        var current = new AtomicReference<GamePackFetch>();
        current.set(new GamePackFetch(new Object(), wire -> {
            var r = ByteBuffer.wrap(wire);
            int id = r.getInt();
            byte[] body = r.get() == 0 ? manifest : "[]".getBytes(StandardCharsets.UTF_8);
            current.get().receive(frame(id, body.length, 0, body));
        }));
        assertThrows(IOException.class, () -> PackCache.materialize(dir, manifestHash,
                key -> current.get().fetch(key, TimeUnit.SECONDS.toNanos(2))));
        assertFalse(java.nio.file.Files.exists(dir.resolve("assets").resolve(goodHash)));
    }

    @Test
    void disconnectOrUnavailableObjectFailsInsteadOfPublishingCacheData() throws IOException {
        var link = new AtomicReference<GamePackFetch>();
        link.set(new GamePackFetch(new Object(), ignored -> link.get().close()));
        assertThrows(IOException.class, () ->
                link.get().fetch("assets/" + "ab".repeat(32), TimeUnit.SECONDS.toNanos(2)));
        assertThrows(IOException.class, () ->
                link.get().fetch("assets/" + "ab".repeat(32), TimeUnit.SECONDS.toNanos(2)));
        link.set(new GamePackFetch(new Object(), bytes -> {
            int id = ByteBuffer.wrap(bytes).getInt();
            link.get().receive(frame(id, -1, 0, new byte[0]));
        }));
        assertThrows(IOException.class, () ->
                link.get().fetch("assets/" + "ab".repeat(32), TimeUnit.SECONDS.toNanos(2)));
    }
}
