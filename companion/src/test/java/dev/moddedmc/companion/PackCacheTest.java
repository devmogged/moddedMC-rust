package dev.moddedmc.companion;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.UUID;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipOutputStream;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import static org.junit.jupiter.api.Assertions.*;

class PackCacheTest {
    @TempDir Path cache;
    private static final byte[] META = "{}".getBytes(StandardCharsets.UTF_8);
    private static final byte[] MODEL = "model".getBytes(StandardCharsets.UTF_8);

    @Test
    void fetchesOnlyMissingBlobsAndRebuildsOffline() throws Exception {
        var requests = new ArrayList<String>();
        byte[] manifest = manifest("assets/example/model.json");
        var id = hash(manifest);
        Files.createDirectories(cache.resolve("assets"));
        Files.write(cache.resolve("assets").resolve(hash(META)), META);
        Path zip = PackCache.materialize(cache, id, key -> {
            requests.add(key);
            return new ByteArrayInputStream(key.startsWith("manifest-") ? manifest : MODEL);
        });
        assertEquals(List.of("manifest-" + id + ".json", "assets/" + hash(MODEL)), requests);
        Files.delete(zip);
        zip = PackCache.materialize(cache, id, key -> { throw new AssertionError(key); });
        try (var pack = new ZipFile(zip.toFile())) {
            var entry = pack.getEntry("assets/example/model.json");
            assertArrayEquals(MODEL, pack.getInputStream(entry).readAllBytes());
        }
        Files.write(cache.resolve("assets").resolve(hash(MODEL)), new byte[MODEL.length]);
        assertThrows(IOException.class, () -> PackCache.materialize(cache, id,
                key -> new ByteArrayInputStream(new byte[MODEL.length])));
    }

    @Test
    void evictsOldCacheFilesWithoutTouchingDownloadedPacks() throws Exception {
        Path downloads = Files.createDirectory(cache.resolve("downloads"));
        Files.createDirectories(cache.resolve("assets"));
        Path oldBlob = cache.resolve("assets").resolve("1".repeat(64));
        Files.write(oldBlob, new byte[1024]);
        Files.setLastModifiedTime(oldBlob, java.nio.file.attribute.FileTime.fromMillis(1));
        Path legacyZip = cache.resolve("pack-" + "2".repeat(64) + ".zip");
        Files.write(legacyZip, new byte[1024]);
        Files.setLastModifiedTime(legacyZip, java.nio.file.attribute.FileTime.fromMillis(1));
        Path oldManifest = cache.resolve("manifest-" + "3".repeat(64) + ".json");
        Files.write(oldManifest, new byte[1024]);
        Files.setLastModifiedTime(oldManifest, java.nio.file.attribute.FileTime.fromMillis(1));
        byte[] manifest = manifest("assets/example/model.json");
        var fetch = (PackCache.Fetch) key -> new ByteArrayInputStream(key.startsWith("manifest-") ? manifest :
                key.endsWith(hashUnchecked(META)) ? META : MODEL);
        long budget = manifest.length + META.length + MODEL.length;
        Path first = PackCache.materialize(cache, downloads, hash(manifest), fetch, budget);
        assertFalse(Files.exists(oldBlob));
        assertFalse(Files.exists(legacyZip));
        assertFalse(Files.exists(oldManifest));
        Path second = PackCache.materialize(cache, downloads, hash(manifest), key -> {
            throw new AssertionError(key);
        }, budget);
        assertNotEquals(first, second);
        assertTrue(Files.exists(first));
        try (var pack = new ZipFile(second.toFile())) {
            assertArrayEquals(MODEL, pack.getInputStream(pack.getEntry("assets/example/model.json")).readAllBytes());
        }
        PackCache.releaseDownload(first);
        assertFalse(Files.exists(first));
        assertTrue(Files.exists(second));
        PackCache.releaseDownload(second);
        assertFalse(Files.exists(second));
    }

    @Test
    void warmManagedReconnectUsesVerifiedAssemblyWithoutReadingIndividualBlobs() throws Exception {
        Path downloads = Files.createDirectory(cache.resolve("downloads"));
        byte[] manifest = manifest("assets/example/model.json");
        String id = hash(manifest);
        var fetch = (PackCache.Fetch) key -> new ByteArrayInputStream(key.startsWith("manifest-") ? manifest :
                key.endsWith(hashUnchecked(META)) ? META : MODEL);
        Path first = PackCache.materialize(cache, downloads, id, fetch);
        Path second = null;
        try {
            assertTrue(Files.isRegularFile(cache.resolve("pack-" + id + ".zip")));
            Files.delete(cache.resolve("assets").resolve(hash(META)));
            Files.delete(cache.resolve("assets").resolve(hash(MODEL)));
            second = PackCache.materialize(cache, downloads, id, key -> {
                throw new AssertionError("Warm reconnect fetched " + key);
            });
            assertNotEquals(first, second);
            assertArrayEquals(Files.readAllBytes(first), Files.readAllBytes(second));
            PackCache.releaseDownload(first);
            assertFalse(Files.exists(first));
            try (var pack = new ZipFile(second.toFile())) {
                assertArrayEquals(MODEL, pack.getInputStream(pack.getEntry("assets/example/model.json")).readAllBytes());
            }
        } finally {
            PackCache.releaseDownload(first);
            PackCache.releaseDownload(second);
        }
    }

    @Test
    void rejectsTamperedAssemblyAndRebuildsOnlyFromVerifiedBlobs() throws Exception {
        Path downloads = Files.createDirectory(cache.resolve("downloads"));
        byte[] manifest = manifest("assets/example/model.json");
        String id = hash(manifest);
        var fetch = (PackCache.Fetch) key -> new ByteArrayInputStream(key.startsWith("manifest-") ? manifest :
                key.endsWith(hashUnchecked(META)) ? META : MODEL);
        Path first = PackCache.materialize(cache, downloads, id, fetch);
        Path assembled = cache.resolve("pack-" + id + ".zip");
        Path second = null;
        try {
            // Exact expected names and lengths, but one wrong content digest.
            try (var out = new ZipOutputStream(Files.newOutputStream(assembled))) {
                out.putNextEntry(new ZipEntry("pack.mcmeta"));
                out.write(META);
                out.closeEntry();
                out.putNextEntry(new ZipEntry("assets/example/model.json"));
                out.write(new byte[MODEL.length]);
                out.closeEntry();
            }
            second = PackCache.materialize(cache, downloads, id, key -> {
                throw new AssertionError("Valid local blobs should repair the archive: " + key);
            });
            try (var pack = new ZipFile(second.toFile())) {
                assertArrayEquals(MODEL, pack.getInputStream(pack.getEntry("assets/example/model.json")).readAllBytes());
            }
            // A bad cached archive and bad source blob may not bypass validation.
            Files.write(assembled, new byte[]{0});
            Files.write(cache.resolve("assets").resolve(hash(MODEL)), new byte[MODEL.length]);
            assertThrows(IOException.class, () -> PackCache.materialize(cache, downloads, id,
                    key -> new ByteArrayInputStream(new byte[MODEL.length])));
        } finally {
            PackCache.releaseDownload(first);
            PackCache.releaseDownload(second);
        }
    }

    @Test
    void cleansAbandonedDownloadsButRetainsActiveAndVanillaPacks() throws Exception {
        Path root = Files.createDirectory(cache.resolve("downloads"));
        Path oldDirectory = Files.createDirectory(root.resolve(UUID.randomUUID().toString()));
        Path activeDirectory = Files.createDirectory(root.resolve(UUID.randomUUID().toString()));
        Path abandoned = Files.write(oldDirectory.resolve("pack-" + "1".repeat(64) + "-"
                + UUID.randomUUID() + ".zip"), new byte[1024]);
        Path temporary = Files.write(oldDirectory.resolve("pack-123.tmp"), new byte[1024]);
        Path vanilla = Files.write(oldDirectory.resolve("2".repeat(40)), new byte[1024]);
        Path unrelated = Files.write(root.resolve("pack-123.tmp"), new byte[1024]);
        byte[] manifest = manifest("assets/example/model.json");
        Path active = PackCache.materialize(cache, activeDirectory, hash(manifest),
                key -> new ByteArrayInputStream(key.startsWith("manifest-") ? manifest :
                        key.endsWith(hashUnchecked(META)) ? META : MODEL));
        try {
            PackCache.cleanupDownloads(root);
            assertFalse(Files.exists(abandoned));
            assertFalse(Files.exists(temporary));
            assertTrue(Files.exists(vanilla));
            assertTrue(Files.exists(unrelated));
            try (var pack = new ZipFile(active.toFile())) {
                assertArrayEquals(MODEL, pack.getInputStream(pack.getEntry("assets/example/model.json")).readAllBytes());
            }
        } finally {
            PackCache.releaseDownload(active);
        }
        assertFalse(Files.exists(active));
    }

    @Test
    void rejectsUnverifiedManifestsAndUnsafePaths() throws Exception {
        var manifest = manifest("assets/example/../escape");
        assertThrows(IOException.class, () -> PackCache.materialize(cache, "0".repeat(64),
                key -> new ByteArrayInputStream(manifest)));
        var requests = new ArrayList<String>();
        assertThrows(IOException.class, () -> PackCache.materialize(cache, hash(manifest), key -> {
            requests.add(key);
            return new ByteArrayInputStream(manifest);
        }));
        assertEquals(1, requests.size());
    }

    private static byte[] manifest(String path) throws Exception {
        return """
                {"pack_version":"%s","assets":[
                  {"path":"pack.mcmeta","sha256":"%s","size":2},
                  {"path":"%s","sha256":"%s","size":5}]}
                """.formatted("0".repeat(64), hash(META), path, hash(MODEL)).getBytes(StandardCharsets.UTF_8);
    }

    private static String hash(byte[] data) throws Exception {
        return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(data));
    }

    private static String hashUnchecked(byte[] data) {
        try { return hash(data); }
        catch (Exception impossible) { throw new AssertionError(impossible); }
    }
}
