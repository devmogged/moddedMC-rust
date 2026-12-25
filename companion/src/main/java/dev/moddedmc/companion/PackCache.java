package dev.moddedmc.companion;

import com.google.gson.Gson;
import com.google.gson.JsonParseException;
import java.io.BufferedOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.LinkOption;
import java.nio.file.attribute.FileTime;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HashSet;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.List;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.UUID;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipOutputStream;

public final class PackCache {
    private static final int MAX_MANIFEST = 24 * 1024 * 1024;
    private static final int MAX_ASSETS = 120_000;
    private static final int MAX_ASSET = 8 * 1024 * 1024;
    private static final long MAX_PACK = 256L * 1024 * 1024;
    private static final long MAX_CACHE = 512L * 1024 * 1024;
    private static final Map<Path, Long> downloaded = new ConcurrentHashMap<>();
    private static final Set<Path> retired = ConcurrentHashMap.newKeySet();
    private static final Gson JSON = new Gson();

    private record Manifest(String pack_version, List<Asset> assets) {}
    private record Asset(String path, String sha256, Integer size) {}

    @FunctionalInterface
    public interface Fetch {
        InputStream open(String key) throws IOException;

        default InputStream openVerified(String key, int expectedSize) throws IOException {
            return open(key);
        }
    }

    static final int WINDOW_OBJECTS = 16;
    private static final long WINDOW_BYTES = MAX_ASSET;
    record Missing(String key, int size) {}
    record ArchiveOffer(int bytes, String sha1) {}
    /** Game transport only. HTTP and existing fetch providers retain serial semantics. */
    interface Prefetch extends Fetch {
        void prepare(List<Missing> missing) throws IOException;
        void endWindow();
        default ArchiveOffer archiveOffer() { return null; }
        default InputStream openArchiveSlice(String hash, int index, int expectedSize) throws IOException {
            throw new IOException("Pack archive slices are not available");
        }
    }

    public static Path materialize(Path cache, String id, Fetch fetch) throws IOException {
        return materialize(cache, cache, id, fetch, MAX_CACHE);
    }

    static Path materialize(Path cache, Path downloads, String id, Fetch fetch) throws IOException {
        return materialize(cache, downloads, id, fetch, MAX_CACHE);
    }

    static synchronized Path materialize(Path cache, Path downloads, String id, Fetch fetch, long budget) throws IOException {
        if (!validHash(id)) throw new IOException("Invalid manifest hash");
        Files.createDirectories(cache);
        Files.createDirectories(downloads);
        boolean managed = !cache.toAbsolutePath().normalize().equals(downloads.toAbsolutePath().normalize());
        // The game's resource manager owns each download until its removal is complete.
        Path zip = downloads.resolve("pack-" + id + (managed ? "-" + UUID.randomUUID() : "") + ".zip");
        try {
            Exception packFailure = null;
            try {
                Manifest manifest = manifest(cache, id, fetch);
                Path assembled = cache.resolve("pack-" + id + ".zip");
                if (!managed || !reuseAssembly(assembled, zip, manifest, budget)) {
                    if (fetch instanceof Prefetch game && coldArchive(cache, manifest, game.archiveOffer())) {
                        assembleArchive(cache, zip, manifest, game);
                    } else {
                        assemble(cache, zip, manifest, fetch);
                    }
                    if (managed) rememberAssembly(cache, assembled, zip, budget);
                }
            } catch (IOException | RuntimeException error) {
                packFailure = error;
                throw error;
            } finally {
                try {
                    prune(cache, zip, budget);
                } catch (IOException | RuntimeException cleanup) {
                    if (packFailure == null) throw cleanup;
                    // The caller uses the primary timeout to select the verified ZIP fallback.
                    packFailure.addSuppressed(cleanup);
                }
            }
            if (managed) {
                for (Path path : retired) releaseDownload(path);
                long size = Files.size(zip);
                long used = downloaded.values().stream().mapToLong(Long::longValue).sum();
                if (used + size > MAX_CACHE) throw new IOException("Too many active moddedMC resource packs");
                downloaded.put(zip.toAbsolutePath().normalize(), size);
            }
            return zip;
        } catch (IOException | RuntimeException error) {
            if (managed) {
                try { Files.deleteIfExists(zip); }
                catch (IOException cleanup) { error.addSuppressed(cleanup); }
            }
            throw error;
        }
    }

    // Archive-only fallback: there is no per-asset manifest to assemble.
    static synchronized Path materializeWhole(Path cache, Path downloads, WholePackZip.Offer offer,
            int vanillaMax, long deadline, WholePackZip.Slices slices) throws IOException {
        try {
            return materializeWholePack(cache, downloads, offer, vanillaMax, deadline, slices);
        } finally {
            slices.close();
        }
    }

    private static Path materializeWholePack(Path cache, Path downloads, WholePackZip.Offer offer,
            int vanillaMax, long deadline, WholePackZip.Slices slices) throws IOException {
        if (!validHash(offer.sha256()) || offer.sha1() == null || !offer.sha1().matches("[0-9a-f]{40}")
                || offer.bytes() <= 0 || offer.bytes() > WholePackZip.LIMITS.zip() || offer.bytes() > vanillaMax)
            throw new IOException("Invalid whole resource ZIP size or digest");
        WholePackZip.checkDeadline(deadline);
        Files.createDirectories(cache);
        Files.createDirectories(downloads);
        boolean managed = !cache.toAbsolutePath().normalize().equals(downloads.toAbsolutePath().normalize());
        if (managed) {
            for (Path path : retired) releaseDownload(path);
            long active = downloaded.values().stream().mapToLong(Long::longValue).sum();
            if (active + offer.bytes() > MAX_CACHE) throw new IOException("Too many active moddedMC resource packs");
        }
        Path assembled = cache.resolve("pack-" + offer.sha256() + ".zip");
        Path zip = downloads.resolve("pack-" + offer.sha256() + (managed ? "-" + UUID.randomUUID() : "") + ".zip");
        Path temporary = Files.createTempFile(downloads, "pack-", ".tmp");
        boolean published = false;
        try {
            boolean warm = false;
            if (Files.isRegularFile(assembled, LinkOption.NOFOLLOW_LINKS)
                    && Files.size(assembled) == offer.bytes()) {
                try (var input = Files.newInputStream(assembled);
                        var out = new BufferedOutputStream(Files.newOutputStream(temporary))) {
                    transferExact(input, out, offer.bytes(), deadline);
                    warm = true;
                } catch (IOException invalidCache) {
                    WholePackZip.checkDeadline(deadline);
                }
                if (warm) {
                    try {
                        WholePackZip.verify(temporary, offer, WholePackZip.LIMITS, vanillaMax, deadline);
                        Files.setLastModifiedTime(assembled, FileTime.fromMillis(System.currentTimeMillis()));
                    } catch (IOException invalidCache) {
                        WholePackZip.checkDeadline(deadline);
                        warm = false;
                    }
                }
            }
            if (!warm) {
                try (var out = new BufferedOutputStream(Files.newOutputStream(temporary))) {
                    int remaining = offer.bytes();
                    for (int index = 0; remaining > 0; index++) {
                        int expected = Math.min(PackFrames.ARCHIVE_SLICE_BYTES, remaining);
                        try (var input = slices.open(offer.sha256(), index, expected)) {
                            transferExact(input, out, expected, deadline);
                        }
                        remaining -= expected;
                    }
                }
                WholePackZip.verify(temporary, offer, WholePackZip.LIMITS, vanillaMax, deadline);
            }
            Files.move(temporary, zip, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            published = true;
            if (managed && !warm) rememberAssembly(cache, assembled, zip, MAX_CACHE);
            prune(cache, managed ? assembled : zip, MAX_CACHE);
            if (managed) downloaded.put(zip.toAbsolutePath().normalize(), (long) offer.bytes());
            return zip;
        } catch (IOException | RuntimeException error) {
            if (published && managed) {
                try { Files.deleteIfExists(zip); }
                catch (IOException cleanup) { error.addSuppressed(cleanup); }
            }
            throw error;
        } finally {
            Files.deleteIfExists(temporary);
        }
    }

    private static void transferExact(InputStream input, OutputStream out, int expected, long deadline)
            throws IOException {
        byte[] buffer = new byte[64 * 1024];
        for (int remaining = expected; remaining > 0;) {
            WholePackZip.checkDeadline(deadline);
            int n = input.read(buffer, 0, Math.min(remaining, buffer.length));
            if (n <= 0) throw new IOException("Short whole resource ZIP slice");
            out.write(buffer, 0, n);
            remaining -= n;
        }
        if (input.read() != -1) throw new IOException("Extra whole resource ZIP bytes");
    }

    /** Called only when Minecraft no longer references a downloaded pack. */
    public static void releaseDownload(Path path) {
        if (path == null) return;
        path = path.toAbsolutePath().normalize();
        if (!downloaded.containsKey(path)) return;
        retired.add(path);
        try {
            Files.deleteIfExists(path);
            downloaded.remove(path);
            retired.remove(path);
        } catch (IOException ignored) {
            // Windows may still have a closing file handle. Retry on the next download.
        }
    }

    /** Remove abandoned companion downloads when Minecraft opens its download queue. */
    public static synchronized void cleanupDownloads(Path root) throws IOException {
        root = root.toAbsolutePath().normalize();
        IOException failure = null;
        try (var directories = Files.list(root)) {
            for (Path directory : directories.toList()) {
                if (!directory.getFileName().toString().matches("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
                        || !Files.isDirectory(directory, LinkOption.NOFOLLOW_LINKS)) continue;
                try (var entries = Files.list(directory)) {
                    for (Path path : entries.toList()) {
                        String name = path.getFileName().toString();
                        if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) || downloaded.containsKey(path)
                                || !(name.matches("pack-[0-9a-f]{64}-[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\\.zip")
                                || name.matches("pack-[0-9]+\\.tmp"))) continue;
                        try {
                            Files.deleteIfExists(path);
                        } catch (IOException error) {
                            if (failure == null) failure = error;
                            else failure.addSuppressed(error);
                        }
                    }
                }
            }
        }
        if (failure != null) throw failure;
    }

    private static Manifest manifest(Path cache, String id, Fetch fetch) throws IOException {
        String key = "manifest-" + id + ".json";
        byte[] bytes = verified(cache.resolve(key), key, id, MAX_MANIFEST, -1, fetch);
        return parse(bytes);
    }

    // A warm reconnect must not open, hash and update thousands of individual
    // cached blobs before Minecraft's connection timeout. The assembled cache
    // is only an acceleration: validate the private copy against the verified
    // manifest before passing it to Minecraft, including its exact entry set.
    private static boolean reuseAssembly(Path assembled, Path zip, Manifest manifest, long budget)
            throws IOException {
        if (!Files.isRegularFile(assembled, LinkOption.NOFOLLOW_LINKS)
                || Files.size(assembled) > budget) return false;
        boolean valid = false;
        try {
            Files.copy(assembled, zip);
            if (!verifyArchive(zip, manifest, null)) return false;
            Files.setLastModifiedTime(assembled, FileTime.fromMillis(System.currentTimeMillis()));
            valid = true;
            return true;
        } catch (IOException invalidCache) {
            // The content-addressed blobs and verified network fetch remain the
            // authoritative recovery path for a damaged/evicted archive.
            return false;
        } finally {
            if (!valid) Files.deleteIfExists(zip);
        }
    }

    // The same exact entry verification guards a retained assembly and a newly
    // received archive. Populate only individually verified digest-named blobs,
    // so subsequent changed catalogs retain the existing incremental cache.
    private static boolean verifyArchive(Path zip, Manifest manifest, Path blobCache) throws IOException {
        try (var pack = new ZipFile(zip.toFile())) {
            if (pack.size() != manifest.assets().size()) return false;
            var remaining = new HashMap<String, Asset>();
            for (Asset asset : manifest.assets()) remaining.put(asset.path(), asset);
            var published = new HashSet<String>();
            var entries = pack.entries();
            while (entries.hasMoreElements()) {
                ZipEntry entry = entries.nextElement();
                Asset asset = remaining.remove(entry.getName());
                if (asset == null || entry.isDirectory() || entry.getSize() != asset.size()) return false;
                try (var in = pack.getInputStream(entry)) {
                    byte[] data = in.readNBytes(asset.size() + 1);
                    if (!matches(data, asset.sha256(), MAX_ASSET, asset.size())) return false;
                    if (blobCache != null && published.add(asset.sha256()))
                        publishVerified(blobCache.resolve(asset.sha256()), data);
                }
            }
            return remaining.isEmpty();
        }
    }

    // A conservative cold-only alternative. Any cached expected object, even
    // an unreadable one, retains the existing per-blob repair/fetch path.
    private static boolean coldArchive(Path cache, Manifest manifest, ArchiveOffer archive) {
        if (archive == null || archive.bytes() <= 0 || archive.bytes() > PackFrames.MAX_ARCHIVE_BYTES
                || archive.sha1() == null || !archive.sha1().matches("[0-9a-f]{40}")) return false;
        long uniqueBytes = 0;
        var seen = new HashSet<String>();
        Path blobs = cache.resolve("assets");
        for (Asset asset : manifest.assets()) {
            if (seen.add(asset.sha256())) {
                if (!Files.notExists(blobs.resolve(asset.sha256()), LinkOption.NOFOLLOW_LINKS)) return false;
                uniqueBytes += asset.size();
            }
        }
        return seen.size() >= 1024 && archive.bytes() <= 2 * uniqueBytes;
    }

    private static void assembleArchive(Path cache, Path zip, Manifest manifest, Prefetch game) throws IOException {
        ArchiveOffer archive = game.archiveOffer();
        if (archive == null) throw new IOException("Missing pack archive offer");
        Path temporary = Files.createTempFile(zip.getParent(), "pack-", ".tmp");
        try {
            var sha256 = digest("SHA-256");
            var sha1 = digest("SHA-1");
            byte[] buffer = new byte[64 * 1024];
            try (var out = new BufferedOutputStream(Files.newOutputStream(temporary))) {
                int remaining = archive.bytes();
                for (int index = 0; remaining > 0; index++) {
                    int expected = Math.min(PackFrames.ARCHIVE_SLICE_BYTES, remaining);
                    try (var in = game.openArchiveSlice(manifest.pack_version(), index, expected)) {
                        for (int need = expected; need > 0;) {
                            int read = in.read(buffer, 0, Math.min(need, buffer.length));
                            if (read <= 0) throw new IOException("Truncated pack archive slice");
                            out.write(buffer, 0, read);
                            sha256.update(buffer, 0, read);
                            sha1.update(buffer, 0, read);
                            need -= read;
                        }
                        if (in.read() != -1) throw new IOException("Oversized pack archive slice");
                    }
                    remaining -= expected;
                }
            }
            var hex = HexFormat.of();
            if (Files.size(temporary) != archive.bytes()
                    || !hex.formatHex(sha256.digest()).equals(manifest.pack_version())
                    || !hex.formatHex(sha1.digest()).equals(archive.sha1()))
                throw new IOException("Pack archive SHA-256, SHA-1 or size mismatch");
            if (!verifyArchive(temporary, manifest, cache.resolve("assets")))
                throw new IOException("Pack archive entries differ from verified manifest");
            Files.move(temporary, zip, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        } finally {
            finishArchiveWindow(temporary, game);
        }
    }

    static void finishArchiveWindow(Path temporary, Prefetch game) throws IOException {
        try {
            Files.deleteIfExists(temporary);
        } finally {
            game.endWindow();
        }
    }

    /** Cache an archive that Minecraft has already verified against its offer. */
    static synchronized void rememberVerifiedZip(Path cache, String manifest, Path zip) {
        if (!validHash(manifest)) return;
        Path assembled = cache.resolve("pack-" + manifest + ".zip");
        rememberAssembly(cache, assembled, zip, MAX_CACHE);
        try {
            prune(cache, assembled, MAX_CACHE);
        } catch (IOException ignored) {
            // A busy cache file can be pruned on the next download.
        }
    }

    private static void rememberAssembly(Path cache, Path assembled, Path zip, long budget) {
        // A small cache budget may intentionally only fit the verified blobs.
        // Failure to store this optional copy must not reject an otherwise
        // verified resource pack.
        try {
            if (Files.size(zip) > budget) return;
            Path temporary = Files.createTempFile(cache, "pack-", ".tmp");
            try {
                Files.copy(zip, temporary, StandardCopyOption.REPLACE_EXISTING);
                Files.move(temporary, assembled, StandardCopyOption.ATOMIC_MOVE,
                        StandardCopyOption.REPLACE_EXISTING);
            } finally {
                Files.deleteIfExists(temporary);
            }
        } catch (IOException ignored) {
            // The managed download remains valid and owned by Minecraft.
        }
    }

    // ZIP headers contain many tiny writes. Keep them off the system-call path when
    // rebuilding a pack from thousands of verified local assets on Windows.
    static ZipOutputStream zipWriter(OutputStream destination) {
        return new ZipOutputStream(new BufferedOutputStream(destination, 64 * 1024));
    }

    private static Path assemble(Path cache, Path zip, Manifest manifest, Fetch fetch) throws IOException {
        Files.createDirectories(cache.resolve("assets"));
        Path temporary = Files.createTempFile(zip.getParent(), "pack-", ".tmp");
        try {
            try (var out = zipWriter(Files.newOutputStream(temporary))) {
                var assets = manifest.assets();
                var game = fetch instanceof Prefetch window ? window : null;
                for (int index = 0; index < assets.size();) {
                    int end = index;
                    long bytes = 0;
                    do {
                        bytes += assets.get(end++).size();
                    } while (end < assets.size() && end - index < WINDOW_OBJECTS
                            && bytes + assets.get(end).size() <= WINDOW_BYTES);
                    try {
                        if (game != null) {
                            var missing = new ArrayList<Missing>();
                            var seen = new HashSet<String>();
                            for (int n = index; n < end; n++) {
                                Asset asset = assets.get(n);
                                String key = "assets/" + asset.sha256();
                                // This is a prefetch hint, not trust: verified() still checks cached bytes.
                                if (seen.add(key) && !Files.isRegularFile(cache.resolve(key)))
                                    missing.add(new Missing(key, asset.size()));
                            }
                            game.prepare(missing);
                        }
                        for (; index < end; index++) {
                            Asset asset = assets.get(index);
                            String blob = "assets/" + asset.sha256();
                            byte[] data = verified(cache.resolve(blob), blob, asset.sha256(), asset.size(), asset.size(), fetch);
                            out.putNextEntry(new ZipEntry(asset.path()));
                            out.write(data);
                            out.closeEntry();
                        }
                    } finally {
                        if (game != null) game.endWindow();
                    }
                }
            }
            Files.move(temporary, zip, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            return zip;
        } finally {
            Files.deleteIfExists(temporary);
        }
    }

    private record CachedFile(Path path, long size, FileTime lastUsed, boolean assembly) {}

    private static void prune(Path cache, Path current, long budget) throws IOException {
        var files = new ArrayList<CachedFile>();
        long total = 0;
        for (Path folder : List.of(cache, cache.resolve("assets"))) {
            if (!Files.isDirectory(folder, LinkOption.NOFOLLOW_LINKS)) continue;
            try (var entries = Files.list(folder)) {
                for (Path path : entries.toList()) {
                    if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) continue;
                    String name = path.getFileName().toString();
                    boolean root = folder.equals(cache);
                    if (!(root ? name.matches("(manifest-[0-9a-f]{64}\\.json|pack-[0-9a-f]{64}\\.zip)")
                            : validHash(name))) {
                        if (name.matches("(asset|pack)-[0-9]+\\.tmp")) {
                            try {
                                Files.deleteIfExists(path);
                            } catch (IOException ignored) {
                                // A stale temporary file is never reused; retry cleanup later.
                            }
                        }
                        continue;
                    }
                    long size = Files.size(path);
                    total += size;
                    if (!path.equals(current)) files.add(new CachedFile(
                            path, size, Files.getLastModifiedTime(path), root && name.endsWith(".zip")));
                }
            }
        }
        // An optional assembled copy must never evict the verified blobs
        // needed to rebuild a pack under a smaller cache budget.
        files.sort(Comparator.comparing(CachedFile::assembly).reversed().thenComparing(CachedFile::lastUsed));
        for (var file : files) {
            if (total <= budget) break;
            if (Files.deleteIfExists(file.path())) total -= file.size();
        }
    }

    private static Manifest parse(byte[] bytes) throws IOException {
        Manifest manifest;
        try {
            manifest = JSON.fromJson(new String(bytes, StandardCharsets.UTF_8), Manifest.class);
        } catch (JsonParseException e) {
            throw new IOException("Invalid pack manifest", e);
        }
        if (manifest == null || !validHash(manifest.pack_version()) || manifest.assets() == null
                || manifest.assets().size() > MAX_ASSETS) {
            throw new IOException("Invalid pack manifest");
        }
        var paths = new HashSet<String>();
        long total = 0;
        for (Asset asset : manifest.assets()) {
            if (asset == null || !validPath(asset.path()) || !paths.add(asset.path())
                    || !validHash(asset.sha256()) || asset.size() == null || asset.size() < 0 || asset.size() > MAX_ASSET) {
                throw new IOException("Invalid asset in pack manifest");
            }
            total += asset.size();
        }
        if (!paths.contains("pack.mcmeta") || total > MAX_PACK) throw new IOException("Invalid pack size or metadata");
        return manifest;
    }

    private static boolean validPath(String path) {
        if ("pack.mcmeta".equals(path)) return true;
        if (path == null || path.length() > 512 || !path.startsWith("assets/")) return false;
        for (String part : path.split("/", -1)) {
            if (part.equals(".") || part.equals("..") || !part.matches("[a-z0-9_.-]+")) return false;
        }
        return true;
    }

    private static boolean validHash(String hash) {
        return hash != null && hash.matches("[0-9a-f]{64}");
    }

    private static byte[] readCached(Path path, int max) {
        if (!Files.isRegularFile(path)) return null;
        try {
            if (Files.size(path) > max) return null;
            try (var in = Files.newInputStream(path)) {
                return in.readNBytes(max + 1);
            }
        } catch (IOException unreadableCache) {
            // Fetch and verify the object normally; never publish from an unreadable cache file.
            return null;
        }
    }

    private static byte[] verified(Path path, String key, String hash, int max, int size, Fetch fetch) throws IOException {
        byte[] cached = readCached(path, max);
        if (cached != null && matches(cached, hash, max, size)) {
            Files.setLastModifiedTime(path, FileTime.fromMillis(System.currentTimeMillis()));
            return cached;
        }
        byte[] data;
        try (var in = fetch.openVerified(key, size)) {
            data = in.readNBytes(max + 1);
        }
        if (!matches(data, hash, max, size)) throw new IOException("SHA-256 or size mismatch for " + key);
        publishVerified(path, data);
        return data;
    }

    private static void publishVerified(Path path, byte[] data) throws IOException {
        Files.createDirectories(path.getParent());
        Path temporary = Files.createTempFile(path.getParent(), "asset-", ".tmp");
        try {
            Files.write(temporary, data);
            Files.move(temporary, path, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        } finally {
            Files.deleteIfExists(temporary);
        }
    }

    private static MessageDigest digest(String algorithm) {
        try {
            return MessageDigest.getInstance(algorithm);
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    private static boolean matches(byte[] data, String hash, int max, int size) {
        if (data.length > max || (size >= 0 && data.length != size)) return false;
        return HexFormat.of().formatHex(digest("SHA-256").digest(data)).equals(hash);
    }
}
