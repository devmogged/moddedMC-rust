package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;
import static org.junit.jupiter.api.Assumptions.assumeFalse;
import static org.junit.jupiter.api.Assumptions.assumeTrue;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.PosixFilePermissions;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.zip.ZipFile;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

final class PackCacheCleanupTest {
    private static final byte[] DATA = "{\"pack\":{\"description\":\"test\"}}".getBytes(StandardCharsets.UTF_8);

    @TempDir Path scratch;

    private static String hash(byte[] input) throws Exception {
        return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(input));
    }

    private record Witness(String manifest, String blob, byte[] bytes) {}

    private static Witness witness() throws Exception {
        String blob = hash(DATA);
        byte[] manifest = """
                {"pack_version":"%s","assets":[{"path":"pack.mcmeta","sha256":"%s","size":%d}]}
                """.formatted("0".repeat(64), blob, DATA.length).getBytes(StandardCharsets.UTF_8);
        return new Witness(hash(manifest), blob, manifest);
    }

    private static void assertVerifiedZip(Path zip) throws IOException {
        try (var archive = new ZipFile(zip.toFile());
             var input = archive.getInputStream(archive.getEntry("pack.mcmeta"))) {
            assertEquals(1, archive.size());
            assertArrayEquals(DATA, input.readAllBytes());
        } finally {
            PackCache.releaseDownload(zip);
        }
    }

    @Test
    void bufferedAssemblyAvoidsTinyWritesWithoutChangingZipBytes() throws IOException {
        class CountingSink extends ByteArrayOutputStream {
            int writes;
            @Override public void write(int value) {
                writes++;
                super.write(value);
            }
            @Override public void write(byte[] data, int offset, int length) {
                if (length > 0) writes++;
                super.write(data, offset, length);
            }
        }
        CountingSink baseline = new CountingSink();
        CountingSink buffered = new CountingSink();
        for (ZipOutputStream zip : List.of(new ZipOutputStream(baseline), PackCache.zipWriter(buffered))) {
            try (zip) {
                for (int i = 0; i < 2048; i++) {
                    ZipEntry entry = new ZipEntry("assets/example/item_" + i + ".json");
                    entry.setTime(946684800000L);
                    zip.putNextEntry(entry);
                    zip.write(DATA);
                    zip.closeEntry();
                }
            }
        }
        assertArrayEquals(baseline.toByteArray(), buffered.toByteArray());
        assertTrue(baseline.writes > 2048);
        assertTrue(buffered.writes < 16, () -> "unexpected underlying writes: " + buffered.writes);
    }

    @Test
    void anUndeletableTempDoesNotAbortARequiredVerifiedPack() throws Exception {
        Path cache = scratch.resolve("cache");
        Path downloads = scratch.resolve("downloads");
        Path assets = Files.createDirectories(cache.resolve("assets"));
        assumeTrue(Files.getFileStore(assets).supportsFileAttributeView("posix"));
        Witness witness = witness();
        Files.write(cache.resolve("manifest-" + witness.manifest() + ".json"), witness.bytes());
        Files.write(assets.resolve(witness.blob()), DATA);
        Path stale = Files.writeString(assets.resolve("asset-123.tmp"), "old disposable cache entry");
        var original = Files.getPosixFilePermissions(assets);
        PackCache.Fetch offline = key -> { throw new IOException("Unexpected network fetch: " + key); };

        try {
            Files.setPosixFilePermissions(assets, PosixFilePermissions.fromString("r-x------"));
            assumeFalse(Files.isWritable(assets), "fixture requires a nonprivileged POSIX process");
            assertVerifiedZip(PackCache.materialize(cache, downloads, witness.manifest(), offline));
            assertTrue(Files.exists(stale));
        } finally {
            Files.setPosixFilePermissions(assets, original);
        }

        assertVerifiedZip(PackCache.materialize(cache, downloads, witness.manifest(), offline));
        assertFalse(Files.exists(stale), "normal cleanup still removes the stale temporary file");
    }

    @Test
    void pruneFailureDoesNotHideAnIncrementalTimeout() throws Exception {
        Path cache = scratch.resolve("cache");
        Path downloads = scratch.resolve("downloads");
        Path assets = Files.createDirectories(cache.resolve("assets"));
        assumeTrue(Files.getFileStore(assets).supportsFileAttributeView("posix"));
        Witness witness = witness();
        Path blocked = Files.write(assets.resolve(witness.blob()), DATA);
        var original = Files.getPosixFilePermissions(assets);
        var timeout = new SocketTimeoutException("Simulated incremental timeout");

        try {
            Files.setPosixFilePermissions(assets, PosixFilePermissions.fromString("r-x------"));
            assertFalse(Files.isWritable(assets), "fixture requires an unwritable asset directory");
            var reported = assertThrows(SocketTimeoutException.class, () ->
                    PackCache.materialize(cache, downloads, witness.manifest(), key -> {
                        assertEquals("manifest-" + witness.manifest() + ".json", key);
                        throw timeout;
                    }, 0));
            assertSame(timeout, reported);
            assertEquals(1, reported.getSuppressed().length);
            assertInstanceOf(IOException.class, reported.getSuppressed()[0]);

            IOException badManifest = assertThrows(IOException.class, () ->
                    PackCache.materialize(cache, downloads, witness.manifest(), key ->
                            new ByteArrayInputStream(new byte[witness.bytes().length]), 0));
            assertTrue(badManifest.getMessage().startsWith("SHA-256 or size mismatch for manifest-"));
            assertFalse(badManifest instanceof SocketTimeoutException);
            assertEquals(1, badManifest.getSuppressed().length);

            // A valid assembly still cannot pass a failed required prune under this tiny budget.
            IOException failedPrune = assertThrows(IOException.class, () ->
                    PackCache.materialize(cache, downloads, witness.manifest(), key -> {
                        assertEquals("manifest-" + witness.manifest() + ".json", key);
                        return new ByteArrayInputStream(witness.bytes());
                    }, 0));
            assertEquals(0, failedPrune.getSuppressed().length);
            assertTrue(Files.exists(blocked));
            try (var outputs = Files.list(downloads)) {
                assertEquals(0, outputs.count());
            }
        } finally {
            Files.setPosixFilePermissions(assets, original);
        }
    }

    @Test
    void onlyVerifiedBytesReplaceAnUnreadableCachedBlob() throws Exception {
        Path cache = scratch.resolve("cache");
        Path downloads = scratch.resolve("downloads");
        Path assets = Files.createDirectories(cache.resolve("assets"));
        assumeTrue(Files.getFileStore(assets).supportsFileAttributeView("posix"));
        Witness witness = witness();
        Files.write(cache.resolve("manifest-" + witness.manifest() + ".json"), witness.bytes());
        byte[] stale = "stale".getBytes(StandardCharsets.UTF_8);
        Path cached = Files.write(assets.resolve(witness.blob()), stale);
        var original = Files.getPosixFilePermissions(cached);
        var unreadable = PosixFilePermissions.fromString("-w-------");
        var requests = new ArrayList<String>();
        String blobKey = "assets/" + witness.blob();

        try {
            Files.setPosixFilePermissions(cached, unreadable);
            assertFalse(Files.isReadable(cached), "fixture requires an unreadable cached blob");
            assertTrue(Files.isWritable(assets), "cache directory remains writable");

            IOException rejected = assertThrows(IOException.class, () ->
                    PackCache.materialize(cache, downloads, witness.manifest(), key -> {
                        requests.add(key);
                        return new ByteArrayInputStream(new byte[DATA.length]);
                    }));
            assertTrue(rejected.getMessage().startsWith("SHA-256 or size mismatch for assets/"),
                    () -> "expected replacement verification, received " + rejected);
            assertEquals(List.of(blobKey), requests);
            try (var outputs = Files.list(downloads)) {
                assertEquals(0, outputs.count());
            }
            Files.setPosixFilePermissions(cached, original);
            assertArrayEquals(stale, Files.readAllBytes(cached));

            Files.setPosixFilePermissions(cached, unreadable);
            requests.clear();
            assertVerifiedZip(PackCache.materialize(cache, downloads, witness.manifest(), key -> {
                requests.add(key);
                return new ByteArrayInputStream(DATA);
            }));
            assertEquals(List.of(blobKey), requests, "the verified manifest stays cached");
            assertArrayEquals(DATA, Files.readAllBytes(cached));
        } finally {
            Files.setPosixFilePermissions(cached, original);
        }
    }

    @Test
    void anInvalidBlobStillCannotProduceAnArchive() throws Exception {
        Path cache = scratch.resolve("cache");
        Path downloads = scratch.resolve("downloads");
        Witness witness = witness();
        IOException problem = assertThrows(IOException.class, () ->
                PackCache.materialize(cache, downloads, witness.manifest(), key ->
                        new ByteArrayInputStream(key.startsWith("manifest-") ? witness.bytes()
                                : new byte[DATA.length])));
        assertNotNull(problem.getMessage());
        try (var outputs = Files.list(downloads)) {
            assertEquals(0, outputs.count());
        }
        assertFalse(Files.exists(cache.resolve("assets").resolve(witness.blob())));
    }
}
