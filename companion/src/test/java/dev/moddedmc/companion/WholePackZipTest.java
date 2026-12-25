package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.BufferedOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.HexFormat;
import java.util.List;
import java.util.concurrent.TimeUnit;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

final class WholePackZipTest {
    @TempDir Path dir;

    private static byte[] text(String value) { return value.getBytes(StandardCharsets.UTF_8); }
    private static long deadline() { return System.nanoTime() + TimeUnit.SECONDS.toNanos(90); }

    private static WholePackZip.Offer offer(Path zip) throws IOException {
        var sha256 = WholePackZip.integrity("SHA-256");
        var sha1 = WholePackZip.integrity("SHA-1");
        byte[] buffer = new byte[64 * 1024];
        int count = 0;
        try (var in = Files.newInputStream(zip)) {
            int n;
            while ((n = in.read(buffer)) != -1) {
                count += n;
                sha256.update(buffer, 0, n);
                sha1.update(buffer, 0, n);
            }
        }
        var hex = HexFormat.of();
        return new WholePackZip.Offer(count, hex.formatHex(sha256.digest()), hex.formatHex(sha1.digest()));
    }

    private static void putStored(ZipOutputStream z, String name, byte[] data) throws IOException {
        var entry = new ZipEntry(name);
        entry.setMethod(ZipEntry.STORED);
        entry.setSize(data.length);
        var crc = new CRC32();
        crc.update(data);
        entry.setCrc(crc.getValue());
        z.putNextEntry(entry);
        z.write(data);
        z.closeEntry();
    }

    private Path make(String name, byte[] data) throws IOException {
        Path zip = Files.createTempFile(dir, "case-", ".zip");
        try (var z = new ZipOutputStream(Files.newOutputStream(zip))) {
            putStored(z, "pack.mcmeta", text("{}"));
            putStored(z, name, data);
        }
        return zip;
    }

    private static void verify(Path zip, WholePackZip.Offer offer) throws IOException {
        WholePackZip.verify(zip, offer, WholePackZip.LIMITS, WholePackZip.LIMITS.zip(), deadline());
    }

    @Test void exactHashesAndSeparateCompressedExpandedAndClientBounds() throws IOException {
        Path good = make("assets/fixture/lang/en_us.json", text("TEST-UNIQUE"));
        var o = offer(good);
        verify(good, o);
        assertThrows(IOException.class, () -> WholePackZip.verify(
                good, o, WholePackZip.LIMITS, o.bytes() - 1, deadline()));
        assertThrows(IOException.class, () -> verify(good,
                new WholePackZip.Offer(o.bytes() + 1, o.sha256(), o.sha1())));
        assertThrows(IOException.class, () -> verify(good,
                new WholePackZip.Offer(o.bytes(), "0".repeat(64), o.sha1())));
        assertThrows(IOException.class, () -> verify(good,
                new WholePackZip.Offer(o.bytes(), o.sha256(), "0".repeat(40))));
        for (var limit : List.of(new WholePackZip.Limit(1, 2, 30, 15),
                new WholePackZip.Limit(500, 1, 30, 15), new WholePackZip.Limit(500, 2, 4, 15),
                new WholePackZip.Limit(500, 2, 30, 2)))
            assertThrows(IOException.class, () -> WholePackZip.verify(good, o, limit, 500, deadline()));
        assertThrows(IOException.class, () -> WholePackZip.verify(
                good, o, WholePackZip.LIMITS, WholePackZip.LIMITS.zip(), System.nanoTime() - 1));
    }

    @Test void unsafeOrDuplicatePathsAndMissingMetadataAreNeverAccepted() throws IOException {
        for (String name : List.of("assets/fixture/../x", "assets/fixture//x", "/assets/x",
                "assets/fixture/A", "assets/fixture/./x", "assets/fixture\\x")) {
            Path bad = make(name, new byte[2]);
            var o = offer(bad);
            assertThrows(IOException.class, () -> verify(bad, o));
        }
        Path duplicate = Files.createTempFile(dir, "duplicate-", ".zip");
        try (var z = new ZipOutputStream(Files.newOutputStream(duplicate))) {
            for (String name : List.of("pack.mcmeta", "assets/fixture/a.json", "assets/fixture/b.json"))
                putStored(z, name, new byte[]{1});
        }
        byte[] bytes = Files.readAllBytes(duplicate);
        byte[] from = text("assets/fixture/b.json"), to = text("assets/fixture/a.json");
        int changed = 0;
        for (int i = 0; i <= bytes.length - from.length; i++) {
            if (!java.util.Arrays.equals(bytes, i, i + from.length, from, 0, from.length)) continue;
            System.arraycopy(to, 0, bytes, i, to.length);
            changed++;
        }
        assertTrue(changed == 2); // alter local and central names, then recalculate the outer offer
        Files.write(duplicate, bytes);
        var duplicateOffer = offer(duplicate);
        assertThrows(IOException.class, () -> verify(duplicate, duplicateOffer));
        Path absent = Files.createTempFile(dir, "absent-", ".zip");
        try (var z = new ZipOutputStream(Files.newOutputStream(absent))) {
            putStored(z, "assets/fixture/a.json", new byte[]{1});
        }
        var absentOffer = offer(absent);
        assertThrows(IOException.class, () -> verify(absent, absentOffer));
    }

    @Test void corruptedEntriesAndDirectoryCannotBeHiddenByAnOuterHash() throws IOException {
        Path crcBad = make("assets/fixture/data.txt", text("TEST-UNIQUE"));
        byte[] bytes = Files.readAllBytes(crcBad), marker = text("TEST-UNIQUE");
        int at = -1;
        for (int i = 0; i <= bytes.length - marker.length; i++) {
            if (!java.util.Arrays.equals(bytes, i, i + marker.length, marker, 0, marker.length)) continue;
            at = i;
            break;
        }
        assertTrue(at >= 0);
        bytes[at] ^= 1;
        Files.write(crcBad, bytes);
        var o = offer(crcBad);
        assertThrows(IOException.class, () -> verify(crcBad, o));

        Path extraEnd = make("assets/fixture/data.txt", new byte[1]);
        Files.write(extraEnd, new byte[]{1}, StandardOpenOption.APPEND);
        var extraOffer = offer(extraEnd);
        assertThrows(IOException.class, () -> verify(extraEnd, extraOffer));

        Path fakeCount = make("assets/fixture/data.txt", new byte[1]);
        bytes = Files.readAllBytes(fakeCount);
        var fake = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN);
        int end = bytes.length - 22;
        fake.putShort(end + 8, (short) 10_000);
        fake.putShort(end + 10, (short) 10_000);
        Files.write(fakeCount, bytes);
        var countOffer = offer(fakeCount);
        assertThrows(IOException.class, () -> verify(fakeCount, countOffer));
    }

    @Test void syntheticObjectAndZip64PathCountsCanExceedHashedCatalogLimits() throws IOException {
        Path large = Files.createTempFile(dir, "large-entry-", ".zip");
        try (var z = new ZipOutputStream(new BufferedOutputStream(Files.newOutputStream(large)))) {
            putStored(z, "pack.mcmeta", text("{}"));
            z.putNextEntry(new ZipEntry("assets/fixture/data/placeholder.txt"));
            byte[] block = new byte[64 * 1024];
            for (int i = 0; i < 128; i++) z.write(block);
            z.write(1);
            z.closeEntry();
        }
        var largeOffer = offer(large);
        verify(large, largeOffer);
        assertThrows(IOException.class, () -> WholePackZip.verify(large, largeOffer,
                new WholePackZip.Limit(WholePackZip.LIMITS.zip(), WholePackZip.LIMITS.entries(),
                        WholePackZip.LIMITS.unpacked(), 8 * 1024 * 1024), WholePackZip.LIMITS.zip(), deadline()));

        Path many = Files.createTempFile(dir, "many-", ".zip");
        try (var z = new ZipOutputStream(new BufferedOutputStream(Files.newOutputStream(many)))) {
            putStored(z, "pack.mcmeta", text("{}"));
            byte[] empty = new byte[0];
            for (int i = 0; i < 120_000; i++) putStored(z, "assets/fixture/data/" + i + ".txt", empty);
        }
        var manyOffer = offer(many);
        verify(many, manyOffer);
        assertThrows(IOException.class, () -> WholePackZip.verify(many, manyOffer,
                new WholePackZip.Limit(WholePackZip.LIMITS.zip(), 120_000,
                        WholePackZip.LIMITS.unpacked(), WholePackZip.LIMITS.entry()), WholePackZip.LIMITS.zip(), deadline()));
    }
}
