package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipOutputStream;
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

    @Test
    void thousandsOfMissingObjectsAreRequestedInBoundedWindowsNotOneRoundTripEach() throws Exception {
        int count = 3233;
        var objects = new HashMap<String, byte[]>();
        var entries = new java.util.ArrayList<String>();
        for (int i = 0; i < count; i++) {
            byte[] body = ("synthetic-" + i).getBytes(StandardCharsets.UTF_8);
            String hash = digest(body);
            objects.put(hash, body);
            String path = i == 0 ? "pack.mcmeta" : "assets/demo/fixture/" + i + ".txt";
            entries.add("{\"path\":\"" + path + "\",\"sha256\":\"" + hash + "\",\"size\":" + body.length + "}");
        }
        byte[] manifest = ("{\"pack_version\":\"" + "ab".repeat(32) + "\",\"assets\":[" +
                String.join(",", entries) + "]}").getBytes(StandardCharsets.UTF_8);
        String manifestHash = digest(manifest);
        var link = new AtomicReference<GamePackFetch>();
        var queued = new java.util.ArrayList<byte[]>();
        var trips = new int[]{0};
        var sent = new int[]{0};
        link.set(new GamePackFetch(new Object(), wire -> {
            var r = ByteBuffer.wrap(wire);
            int id = r.getInt();
            byte kind = r.get();
            byte[] key = new byte[32];
            r.get(key);
            String hash = HexFormat.of().formatHex(key);
            sent[0]++;
            if (kind == 0) {
                assertEquals(manifestHash, hash);
                trips[0]++;
                for (int pos = 0; pos < manifest.length; pos += PackFrames.CHUNK_BYTES) {
                    int end = Math.min(pos + PackFrames.CHUNK_BYTES, manifest.length);
                    link.get().receive(frame(id, manifest.length, pos, Arrays.copyOfRange(manifest, pos, end)));
                }
            } else {
                byte[] body = objects.get(hash);
                assertNotNull(body);
                queued.add(frame(id, body.length, 0, body));
            }
        }));
        var production = link.get().window(System.nanoTime() + TimeUnit.SECONDS.toNanos(120),
                TimeUnit.SECONDS.toNanos(5));
        var delayed = new PackCache.Prefetch() {
            public void prepare(List<PackCache.Missing> missing) throws IOException {
                assertTrue(missing.size() <= 16);
                assertTrue(missing.stream().mapToLong(PackCache.Missing::size).sum() <= 8L * 1024 * 1024);
                production.prepare(missing);
                assertEquals(missing.size(), queued.size());
                // No response is delivered until the entire lookahead has crossed the link. Return
                // them in reverse order so this also verifies correlation rather than queue order.
                if (!queued.isEmpty()) trips[0]++;
                for (int i = queued.size() - 1; i >= 0; i--) link.get().receive(queued.get(i));
                queued.clear();
            }
            public java.io.InputStream open(String key) throws IOException { return production.open(key); }
            public void endWindow() { production.endWindow(); }
        };
        var zip = PackCache.materialize(dir, manifestHash, delayed);
        try (var z = new java.util.zip.ZipFile(zip.toFile())) {
            assertEquals(count, z.size());
            String path = "assets/demo/fixture/3232.txt";
            try (var entry = z.getInputStream(z.getEntry(path))) {
                assertArrayEquals("synthetic-3232".getBytes(StandardCharsets.UTF_8), entry.readAllBytes());
            }
        }
        assertEquals(count + 1, sent[0]);
        assertEquals(1 + (count + 15) / 16, trips[0]);
        PackCache.materialize(dir, manifestHash, delayed);
        assertEquals(count + 1, sent[0]); // warm reconnect never contacted the peer
    }
    @Test
    void prefetchRejectsUnadvertisedLengthsBeforeReceivingTheBody() throws IOException {
        var link = new AtomicReference<GamePackFetch>();
        link.set(new GamePackFetch(new Object(), wire -> {
            int id = ByteBuffer.wrap(wire).getInt();
            link.get().receive(frame(id, 8 * 1024 * 1024, 0, new byte[]{1}));
        }));
        var game = link.get().window(System.nanoTime() + TimeUnit.SECONDS.toNanos(3),
                TimeUnit.SECONDS.toNanos(1));
        var key = "assets/" + "ac".repeat(32);
        game.prepare(List.of(new PackCache.Missing(key, 1)));
        var failure = assertThrows(IOException.class, () -> game.open(key));
        assertEquals("Pack frame differs from advertised asset size", failure.getMessage());
        game.endWindow();
    }

    @Test
    void readyPrefetchDoesNotCountDiskTimeAgainstLaterCacheRepair() throws Exception {
        var nanos = new java.util.concurrent.atomic.AtomicLong();
        var link = new AtomicReference<GamePackFetch>();
        var first = "assets/" + "a1".repeat(32);
        var repair = "assets/" + "b2".repeat(32);
        var late = "assets/" + "c3".repeat(32);
        var count = new int[]{0};
        link.set(new GamePackFetch(new Object(), wire -> {
            int id = ByteBuffer.wrap(wire).getInt();
            link.get().receive(frame(id, 1, 0, new byte[]{(byte) ++count[0]}));
        }, nanos::get));
        long hard = TimeUnit.MINUTES.toNanos(20);
        var window = link.get().window(hard, TimeUnit.SECONDS.toNanos(20));
        window.prepare(List.of(new PackCache.Missing(first, 1)));
        nanos.set(TimeUnit.SECONDS.toNanos(65)); // disk verified a long cached prefix first
        assertArrayEquals(new byte[]{2}, window.openVerified(repair, 1).readAllBytes());
        assertArrayEquals(new byte[]{1}, window.openVerified(first, 1).readAllBytes());
        nanos.set(hard + 1);
        assertThrows(IOException.class, () -> window.openVerified(late, 1));
        assertEquals(2, count[0]);
    }

    @Test
    void oneReadySiblingCannotPauseTheTimerOnAnUnfinishedResponse() throws Exception {
        var nanos = new java.util.concurrent.atomic.AtomicLong();
        var link = new AtomicReference<GamePackFetch>();
        var one = "assets/" + "a1".repeat(32);
        var two = "assets/" + "b2".repeat(32);
        var other = "assets/" + "c3".repeat(32);
        var waiting = new java.util.ArrayList<Integer>();
        link.set(new GamePackFetch(new Object(), wire -> {
            waiting.add(ByteBuffer.wrap(wire).getInt());
        }, nanos::get));
        var window = link.get().window(TimeUnit.MINUTES.toNanos(20), TimeUnit.SECONDS.toNanos(20));
        window.prepare(List.of(new PackCache.Missing(one, 1), new PackCache.Missing(two, 1)));
        link.get().receive(frame(waiting.get(0), 1, 0, new byte[]{1}));
        nanos.set(TimeUnit.SECONDS.toNanos(21));
        assertThrows(IOException.class, () -> window.openVerified(other, 1));
        assertEquals(2, waiting.size());
        assertArrayEquals(new byte[]{1}, window.openVerified(one, 1).readAllBytes());
        window.endWindow();
    }

    @Test
    void corruptedCacheRecoveryRetainsTheManifestSizeBound() throws Exception {
        var original = new byte[]{1};
        String hash = digest(original);
        byte[] manifest = ("{\"pack_version\":\"" + hash + "\",\"assets\":[{\"path\":\"pack.mcmeta\",\"sha256\":\""
                + hash + "\",\"size\":1}]}").getBytes(StandardCharsets.UTF_8);
        String mhash = digest(manifest);
        java.nio.file.Files.createDirectories(dir.resolve("assets"));
        java.nio.file.Files.write(dir.resolve("assets").resolve(hash), new byte[]{2});
        var link = new AtomicReference<GamePackFetch>();
        link.set(new GamePackFetch(new Object(), wire -> {
            var request = ByteBuffer.wrap(wire);
            int id = request.getInt();
            if (request.get() == 0) link.get().receive(frame(id, manifest.length, 0, manifest));
            else link.get().receive(frame(id, 8 * 1024 * 1024, 0, new byte[]{1}));
        }));
        var transport = link.get().window(System.nanoTime() + TimeUnit.SECONDS.toNanos(10),
                TimeUnit.SECONDS.toNanos(2));
        var failure = assertThrows(IOException.class, () -> PackCache.materialize(dir, mhash, transport));
        assertEquals("Pack frame differs from advertised asset size", failure.getMessage());
        assertArrayEquals(new byte[]{2}, java.nio.file.Files.readAllBytes(dir.resolve("assets").resolve(hash)));
    }

    private record ArchiveFixture(byte[] zip, byte[] manifest, String zipHash, String sha1,
                                  String manifestHash, Map<String, byte[]> objects) {
        PackCache.ArchiveOffer offer() { return new PackCache.ArchiveOffer(zip.length, sha1); }
    }

    private static ArchiveFixture archiveFixture(boolean changed, boolean wrongEntry) throws Exception {
        return archiveFixture(1300, changed, wrongEntry ? "entry" : "");
    }

    private static ArchiveFixture archiveFixture(int count, boolean changed, String fault) throws Exception {
        var objects = new HashMap<String, byte[]>();
        var entries = new java.util.ArrayList<String>();
        var body = new ByteArrayOutputStream();
        var random = new Random(4213);
        String first = null;
        try (var zip = new ZipOutputStream(body)) {
            for (int i = 0; i <= count; i++) {
                byte[] bytes = i == 0 ? "{}".getBytes(StandardCharsets.UTF_8) : new byte[4096];
                if (i != 0) random.nextBytes(bytes);
                if (changed && i == 1) bytes[0] ^= 1;
                String hash = digest(bytes);
                if (i == 1) first = hash;
                String path = i == 0 ? "pack.mcmeta" : "assets/demo/fixture/" + i + ".bin";
                zip.putNextEntry(new ZipEntry(fault.equals("path") && i == count ? "../outside.bin" : path));
                zip.write(bytes);
                zip.closeEntry();
                // A verified ZIP hash alone must not license inconsistent manifest rows.
                String expected = fault.equals("entry") && i == count ? "ab".repeat(32) : hash;
                entries.add("{\"path\":\"" + path + "\",\"sha256\":\"" + expected + "\",\"size\":" + bytes.length + "}");
                objects.put(hash, bytes);
            }
            byte[] duplicate = objects.get(first);
            String path = "assets/demo/fixture/alias.bin";
            zip.putNextEntry(new ZipEntry(path));
            zip.write(duplicate);
            zip.closeEntry();
            entries.add("{\"path\":\"" + path + "\",\"sha256\":\"" + first + "\",\"size\":" + duplicate.length + "}");
        }
        byte[] zip = body.toByteArray();
        String hash = digest(zip);
        String sha1 = HexFormat.of().formatHex(MessageDigest.getInstance("SHA-1").digest(zip));
        byte[] manifest = ("{\"pack_version\":\"" + hash + "\",\"assets\":["
                + String.join(",", entries) + "]}").getBytes(StandardCharsets.UTF_8);
        return new ArchiveFixture(zip, manifest, hash, sha1, digest(manifest), objects);
    }

    private static GamePackFetch archivePeer(ArchiveFixture fixture, int[] requests, String fault) {
        var link = new AtomicReference<GamePackFetch>();
        link.set(new GamePackFetch(new Object(), wire -> {
            var request = ByteBuffer.wrap(wire);
            int id = request.getInt();
            int kind = request.get();
            requests[kind]++;
            byte[] digest = new byte[32];
            request.get(digest);
            String hash = HexFormat.of().formatHex(digest);
            byte[] bytes;
            if (kind == 0) {
                assertEquals(fixture.manifestHash(), hash);
                bytes = fixture.manifest();
            } else if (kind == 1) {
                bytes = fixture.objects().get(hash);
                assertNotNull(bytes);
            } else {
                assertEquals(fixture.zipHash(), hash);
                int start = request.getInt() * PackFrames.ARCHIVE_SLICE_BYTES;
                int end = Math.min(start + PackFrames.ARCHIVE_SLICE_BYTES, fixture.zip().length);
                bytes = Arrays.copyOfRange(fixture.zip(), start, end);
                if (fault.equals("digest") && start == 0) bytes[0] ^= 1;
                if (fault.equals("size")) {
                    link.get().receive(frame(id, bytes.length + 1, 0, new byte[]{1}));
                    return;
                }
                if (fault.equals("disconnect")) {
                    link.get().close();
                    return;
                }
            }
            assertEquals(0, request.remaining());
            for (int offset = 0; offset < bytes.length; offset += PackFrames.CHUNK_BYTES) {
                int end = Math.min(offset + PackFrames.CHUNK_BYTES, bytes.length);
                link.get().receive(frame(id, bytes.length, offset, Arrays.copyOfRange(bytes, offset, end)));
            }
        }));
        return link.get();
    }

    @Test
    void coldArchiveUsesFewSlicesAndKeepsVerifiedWarmIncrementalCache() throws Exception {
        var first = archiveFixture(false, false);
        assertTrue(first.zip().length > PackFrames.ARCHIVE_SLICE_BYTES);
        assertTrue(first.zip().length <= 2 * PackFrames.ARCHIVE_SLICE_BYTES);
        Path cache = dir.resolve("cache"), downloads = dir.resolve("downloads");
        int[] requests = new int[3];
        var peer = archivePeer(first, requests, "");
        Path zip = PackCache.materialize(cache, downloads, first.manifestHash(),
                peer.window(System.nanoTime() + TimeUnit.SECONDS.toNanos(30),
                        TimeUnit.SECONDS.toNanos(5), first.offer()));
        try {
            assertArrayEquals(new int[]{1, 0, 2}, requests);
            assertEquals(first.zipHash(), digest(Files.readAllBytes(zip)));
            try (var verifier = new ZipFile(zip.toFile())) { assertEquals(1302, verifier.size()); }
            try (var blobs = Files.list(cache.resolve("assets"))) {
                assertEquals(first.objects().size(), blobs.count());
            }
            Arrays.fill(requests, 0);
            var warm = archivePeer(first, requests, "");
            Path restored = PackCache.materialize(cache, downloads, first.manifestHash(),
                    warm.window(System.nanoTime() + TimeUnit.SECONDS.toNanos(30),
                            TimeUnit.SECONDS.toNanos(5), first.offer()));
            try { assertArrayEquals(new int[]{0, 0, 0}, requests); }
            finally { PackCache.releaseDownload(restored); }
            var changed = archiveFixture(true, false);
            var next = archivePeer(changed, requests, "");
            Path updated = PackCache.materialize(cache, downloads, changed.manifestHash(),
                    next.window(System.nanoTime() + TimeUnit.SECONDS.toNanos(30),
                            TimeUnit.SECONDS.toNanos(5), changed.offer()));
            try { assertArrayEquals(new int[]{1, 1, 0}, requests); }
            finally { PackCache.releaseDownload(updated); }
        } finally { PackCache.releaseDownload(zip); }
    }

    @Test
    void malformedArchiveDoesNotPublishPackOrRetryThroughOtherTransport() throws Exception {
        var first = archiveFixture(false, false);
        for (String fault : List.of("digest", "size", "disconnect", "sha1", "entry", "path")) {
            var fixture = fault.equals("entry") || fault.equals("path") ? archiveFixture(1300, false, fault) : first;
            Path cache = dir.resolve("cache-" + fault), downloads = dir.resolve("downloads-" + fault);
            int[] requests = new int[3];
            var offer = fault.equals("sha1") ? new PackCache.ArchiveOffer(fixture.zip().length, "ab".repeat(20))
                    : fixture.offer();
            var peer = archivePeer(fixture, requests, fault);
            assertThrows(IOException.class, () -> PackCache.materialize(cache, downloads, fixture.manifestHash(),
                    peer.window(System.nanoTime() + TimeUnit.SECONDS.toNanos(30),
                            TimeUnit.SECONDS.toNanos(5), offer)));
            assertEquals(1, requests[0]);
            assertEquals(0, requests[1]);
            assertEquals(fault.equals("size") || fault.equals("disconnect") ? 1 : 2, requests[2]);
            try (var files = Files.list(downloads)) { assertEquals(0, files.count()); }
            assertFalse(Files.exists(cache.resolve("pack-" + fixture.manifestHash() + ".zip")));
            assertFalse(Files.exists(cache.resolve("assets").resolve("ab".repeat(32))));
            // The original cache contract permits only individually verified blobs
            // to survive a later bad entry; no unverified archive is remembered.
            if (!fault.equals("entry") && !fault.equals("path")) assertFalse(Files.exists(cache.resolve("assets")));
            assertFalse(Files.exists(dir.resolve("outside.bin")));
        }
    }

    private static WholePackZip.Offer wholeOffer(ArchiveFixture fixture) {
        return new WholePackZip.Offer(fixture.zip().length, fixture.zipHash(), fixture.sha1());
    }

    private static Path fetchWhole(Path cache, Path downloads, WholePackZip.Offer offer,
            GamePackFetch peer) throws IOException {
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(30);
        return PackCache.materializeWhole(cache, downloads, offer, WholePackZip.LIMITS.zip(),
                deadline, peer.wholeWindow(deadline, offer));
    }

    @Test
    void wholeZipColdWarmChangedAndCorruptCacheUseOnlyWholeSlices() throws Exception {
        // The archive-only unit intentionally supplies no manifest. Real host
        // negotiation has separate tests and a catalog-ineligible witness.
        var first = archiveFixture(false, false);
        Path cache = dir.resolve("whole-cache"), downloads = dir.resolve("whole-downloads");
        int[] requests = new int[4];
        var offer = wholeOffer(first);
        Path cold = fetchWhole(cache, downloads, offer, archivePeer(first, requests, ""));
        try {
            assertArrayEquals(new int[]{0, 0, 0, 2}, requests);
            assertEquals(first.zipHash(), digest(Files.readAllBytes(cold)));
            assertFalse(Files.exists(cache.resolve("assets")));
            Arrays.fill(requests, 0);
            Path warm = fetchWhole(cache, downloads, offer, archivePeer(first, requests, ""));
            try { assertArrayEquals(new int[]{0, 0, 0, 0}, requests); }
            finally { PackCache.releaseDownload(warm); }
            Path retained = cache.resolve("pack-" + first.zipHash() + ".zip");
            byte[] wrong = Files.readAllBytes(retained);
            wrong[0] ^= 1;
            Files.write(retained, wrong);
            Path repaired = fetchWhole(cache, downloads, offer, archivePeer(first, requests, ""));
            try { assertArrayEquals(new int[]{0, 0, 0, 2}, requests); }
            finally { PackCache.releaseDownload(repaired); }
            Arrays.fill(requests, 0);
            var changed = archiveFixture(true, false);
            Path replacement = fetchWhole(cache, downloads, wholeOffer(changed), archivePeer(changed, requests, ""));
            try {
                assertArrayEquals(new int[]{0, 0, 0, 2}, requests);
                assertEquals(changed.zipHash(), digest(Files.readAllBytes(replacement)));
            } finally { PackCache.releaseDownload(replacement); }
        } finally { PackCache.releaseDownload(cold); }
        try (var files = Files.list(downloads)) { assertEquals(0, files.count()); }
    }

    @Test
    void incompleteOrInvalidWholeZipNeverPublishesAndDoesNotFallBackToObjects() throws Exception {
        for (String fault : List.of("digest", "size", "disconnect", "sha1", "path")) {
            var fixture = fault.equals("path") ? archiveFixture(1300, false, "path") : archiveFixture(false, false);
            var offer = fault.equals("sha1")
                    ? new WholePackZip.Offer(fixture.zip().length, fixture.zipHash(), "ab".repeat(20))
                    : wholeOffer(fixture);
            int[] requests = new int[4];
            Path cache = dir.resolve("whole-cache-" + fault), downloads = dir.resolve("whole-downloads-" + fault);
            assertThrows(IOException.class, () -> fetchWhole(cache, downloads, offer, archivePeer(fixture, requests, fault)));
            assertEquals(0, requests[0] + requests[1] + requests[2]);
            assertEquals(fault.equals("size") || fault.equals("disconnect") ? 1 : 2, requests[3]);
            try (var files = Files.list(downloads)) { assertEquals(0, files.count()); }
            assertFalse(Files.exists(cache.resolve("pack-" + fixture.zipHash() + ".zip")));
            assertFalse(Files.exists(cache.resolve("assets")));
        }
    }

    @Test
    void archiveWindowIsReleasedEvenWhenTemporaryCleanupFails() throws IOException {
        Path temporary = Files.createDirectory(dir.resolve("nonempty"));
        Files.writeString(temporary.resolve("retained"), "fixture");
        var ended = new int[1];
        var window = new PackCache.Prefetch() {
            public void prepare(List<PackCache.Missing> missing) { throw new AssertionError("no request"); }
            public java.io.InputStream open(String key) { throw new AssertionError("no request"); }
            public void endWindow() { ended[0]++; }
        };
        assertThrows(IOException.class, () -> PackCache.finishArchiveWindow(temporary, window));
        assertEquals(1, ended[0]);
        assertTrue(Files.isRegularFile(temporary.resolve("retained")));
    }

    @Test
    void smallColdPackRetainsExistingBlobTransportEvenWithArchiveOffer() throws Exception {
        var fixture = archiveFixture(10, false, "");
        int[] requests = new int[3];
        var peer = archivePeer(fixture, requests, "");
        Path zip = PackCache.materialize(dir.resolve("small-cache"), dir.resolve("small-downloads"),
                fixture.manifestHash(), peer.window(System.nanoTime() + TimeUnit.SECONDS.toNanos(30),
                        TimeUnit.SECONDS.toNanos(5), fixture.offer()));
        try { assertArrayEquals(new int[]{1, 11, 0}, requests); }
        finally { PackCache.releaseDownload(zip); }
    }

    @Test
    void slowHomeTransferContinuesOnlyWhileActualBytesAdvanceBeforeTheHardLimit() {
        long second = TimeUnit.SECONDS.toNanos(1);
        var transfer = new GamePackFetch.TransferBudget(GamePackFetch.SESSION_NANOS, GamePackFetch.NO_PROGRESS_NANOS);
        var silent = new GamePackFetch.TransferBudget(GamePackFetch.SESSION_NANOS, GamePackFetch.NO_PROGRESS_NANOS);
        transfer.start(0L); silent.start(0L);
        for (int i = 1; i <= 1200; i++) {
            long now = i * second;
            transfer.content(64 * 1024, now);
            silent.start(now); silent.content(0, now);
            if (i == 180) {
                assertTrue(transfer.remaining(now) > 0, "progressing 5 Mbit/s cold pack exceeds two minutes");
                assertTrue(silent.remaining(now) <= 0);
                silent.content(1, now);
                assertTrue(silent.remaining(now) <= 0, "late bytes cannot revive a timeout");
                assertTrue(silent.resultRemaining(now, true) > 0, "already validated sibling is disk-only");
                assertTrue(silent.resultRemaining(now, false) <= 0, "unreceived sibling is still stalled");
            }
        }
        assertTrue(transfer.remaining(GamePackFetch.SESSION_NANOS) <= 0);
        assertTrue(transfer.resultRemaining(GamePackFetch.SESSION_NANOS, true) <= 0);
        transfer.pause(); transfer.start(GamePackFetch.SESSION_NANOS);
        assertTrue(transfer.remaining(GamePackFetch.SESSION_NANOS) <= 0);
    }

    @Test
    void fastLocalPeerGetsOnlyAShortBurstAndSlowLinksKeepTheirFullWindow() {
        long second = TimeUnit.SECONDS.toNanos(1);
        var budget = new GamePackFetch.RequestBudget(0);
        long clock = 0;
        var sends = new java.util.ArrayList<Long>();
        for (int i = 0; i < 3234; i++) {
            long delay = budget.claimOrWait(clock);
            if (delay > 0) {
                clock += delay;
                assertEquals(0L, budget.claimOrWait(clock));
            }
            sends.add(clock);
        }
        assertEquals(16, sends.stream().filter(t -> t == 0).count());
        assertEquals((3234L - 16) * GamePackFetch.RequestBudget.INTERVAL, clock);
        // At any point, one originally full bucket plus sustained traffic
        // fits under this ceiling in a half-open one-second interval.
        int earlier = 0;
        for (int i = 0; i < sends.size(); i++) {
            while (sends.get(i) - sends.get(earlier) >= second) earlier++;
            assertTrue(i - earlier + 1 <= 16 + 128);
        }
        var wan = new GamePackFetch.RequestBudget(0);
        for (int wave = 0; wave < 203; wave++) {
            long now = wave * TimeUnit.MILLISECONDS.toNanos(150);
            for (int j = 0; j < 16; j++) assertEquals(0L, wan.claimOrWait(now));
            assertTrue(wan.claimOrWait(now) > 0); // no accidental seventeenth token
        }
    }
}
