package dev.moddedmc.companion;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HashSet;
import java.util.HexFormat;
import java.util.zip.CRC32;
import java.util.zip.ZipFile;

/** Strict validation of one private immutable ZIP for an archive-only game offer. */
final class WholePackZip {
    record Limit(int zip, int entries, long unpacked, int entry) {}
    static final Limit LIMITS = new Limit(128 * 1024 * 1024, 200_000, 512L * 1024 * 1024, 64 * 1024 * 1024);
    private static final long MAX_CENTRAL_DIRECTORY = 32L * 1024 * 1024;
    record Offer(int bytes, String sha256, String sha1) {}

    private WholePackZip() {}

    interface Slices {
        java.io.InputStream open(String digest, int index, int bytes) throws IOException;
        void close();
    }

    static void checkDeadline(long deadline) throws IOException {
        if (deadline - System.nanoTime() <= 0 || Thread.currentThread().isInterrupted())
            throw new IOException("Whole ZIP validation deadline elapsed");
    }

    private static boolean safeName(String name) {
        if ("pack.mcmeta".equals(name)) return true;
        if (name == null || name.length() > 512 || !name.startsWith("assets/")) return false;
        for (String part : name.split("/", -1)) {
            if (part.isEmpty() || part.equals(".") || part.equals("..")) return false;
            for (int i = 0; i < part.length(); i++) {
                char ch = part.charAt(i);
                if (!(ch >= 'a' && ch <= 'z' || ch >= '0' && ch <= '9'
                        || ch == '-' || ch == '_' || ch == '.')) return false;
            }
        }
        return true;
    }

    static MessageDigest integrity(String name) {
        try {
            return MessageDigest.getInstance(name);
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e);
        }
    }

    private static long uint(int n) { return Integer.toUnsignedLong(n); }
    private static int ushort(short n) { return Short.toUnsignedInt(n); }

    private static ByteBuffer readAt(FileChannel file, long offset, int n) throws IOException {
        if (n < 0 || offset < 0 || offset > file.size() - n)
            throw new IOException("Invalid central directory offset");
        var data = ByteBuffer.allocate(n).order(ByteOrder.LITTLE_ENDIAN);
        while (data.hasRemaining()) {
            int got = file.read(data, offset + data.position());
            if (got <= 0) throw new IOException("Truncated ZIP directory");
        }
        return data.flip();
    }

    /** Bound directory allocation before opening ZipFile, including ZIP64 entry counts. */
    private static void preflightDirectory(Path zip, Limit bound, long deadline) throws IOException {
        try (var in = FileChannel.open(zip, StandardOpenOption.READ)) {
            long size = in.size();
            checkDeadline(deadline);
            if (size < 22) throw new IOException("Missing ZIP end record");
            int tailLength = (int) Math.min(size, 22 + 65535);
            long tailOffset = size - tailLength;
            var tail = readAt(in, tailOffset, tailLength);
            int eocd = -1;
            for (int i = tailLength - 22; i >= 0; i--) {
                if (tail.getInt(i) == 0x06054b50 && i + 22 + ushort(tail.getShort(i + 20)) == tailLength) {
                    eocd = i;
                    break;
                }
            }
            if (eocd < 0 || tail.getShort(eocd + 4) != 0 || tail.getShort(eocd + 6) != 0)
                throw new IOException("Missing single-disk ZIP end record");
            long diskEntries = ushort(tail.getShort(eocd + 8));
            long count = ushort(tail.getShort(eocd + 10));
            long centralBytes = uint(tail.getInt(eocd + 12));
            long centralOffset = uint(tail.getInt(eocd + 16));
            long endOffset = tailOffset + eocd;
            if (count == 65535 || diskEntries == 65535 || centralBytes == 0xffffffffL || centralOffset == 0xffffffffL) {
                var locator = readAt(in, endOffset - 20, 20);
                if (locator.getInt(0) != 0x07064b50 || locator.getInt(4) != 0 || locator.getInt(16) != 1)
                    throw new IOException("Invalid single-disk ZIP64 locator");
                long zip64Offset = locator.getLong(8);
                var end64 = readAt(in, zip64Offset, 56);
                long recordLen = end64.getLong(4);
                if (end64.getInt(0) != 0x06064b50 || recordLen < 44
                        || end64.getInt(16) != 0 || end64.getInt(20) != 0
                        || zip64Offset > endOffset - 20 || recordLen != endOffset - 20 - zip64Offset - 12)
                    throw new IOException("Invalid ZIP64 end record");
                diskEntries = end64.getLong(24);
                count = end64.getLong(32);
                centralBytes = end64.getLong(40);
                centralOffset = end64.getLong(48);
                endOffset = zip64Offset;
            }
            if (count <= 0 || count != diskEntries || count > bound.entries() || centralBytes < 46 * count
                    || centralBytes > MAX_CENTRAL_DIRECTORY || centralOffset < 0 || centralOffset > endOffset
                    || centralBytes != endOffset - centralOffset)
                throw new IOException("Central directory exceeds bounded single-archive layout");
        }
    }

    static void verify(Path zip, Offer offer, Limit bound, int vanillaMax, long deadline) throws IOException {
        if (offer.bytes() <= 0 || offer.bytes() > bound.zip() || offer.bytes() > vanillaMax
                || offer.sha256() == null || !offer.sha256().matches("[0-9a-f]{64}")
                || offer.sha1() == null || !offer.sha1().matches("[0-9a-f]{40}")
                || !Files.isRegularFile(zip, LinkOption.NOFOLLOW_LINKS)
                || Files.size(zip) != offer.bytes())
            throw new IOException("Invalid exact archive offer");
        byte[] buffer = new byte[64 * 1024];
        var sha256 = integrity("SHA-256");
        var sha1 = integrity("SHA-1");
        int streamed = 0;
        try (var in = Files.newInputStream(zip)) {
            int n;
            while ((n = in.read(buffer)) != -1) {
                checkDeadline(deadline);
                streamed += n;
                if (streamed > offer.bytes()) throw new IOException("Extra compressed bytes");
                sha256.update(buffer, 0, n);
                sha1.update(buffer, 0, n);
            }
        }
        var hex = HexFormat.of();
        if (streamed != offer.bytes() || !hex.formatHex(sha256.digest()).equals(offer.sha256())
                || !hex.formatHex(sha1.digest()).equals(offer.sha1()))
            throw new IOException("Whole ZIP hash or size mismatch");

        preflightDirectory(zip, bound, deadline);
        verifyEntries(zip, bound, deadline, buffer);
        checkDeadline(deadline);
    }

    private static void verifyEntries(Path zip, Limit bound, long deadline, byte[] buffer) throws IOException {
        // Verify each actual decoded count and CRC, not just its central directory claims.
        // Entries are never extracted to paths.
        try (var archive = new ZipFile(zip.toFile())) {
            if (archive.size() < 1 || archive.size() > bound.entries())
                throw new IOException("Archive entry limit");
            var names = new HashSet<String>();
            long total = 0;
            var entries = archive.entries();
            while (entries.hasMoreElements()) {
                var entry = entries.nextElement();
                checkDeadline(deadline);
                long expected = entry.getSize();
                if (entry.isDirectory() || !safeName(entry.getName()) || !names.add(entry.getName())
                        || expected < 0 || expected > bound.entry() || expected > bound.unpacked() - total)
                    throw new IOException("Invalid archive entry");
                if (entry.getCrc() < 0) throw new IOException("Missing entry CRC");
                var crc = new CRC32();
                long seen = 0;
                try (var in = archive.getInputStream(entry)) {
                    int n;
                    while ((n = in.read(buffer)) != -1) {
                        checkDeadline(deadline);
                        seen += n;
                        if (seen > expected || seen > bound.entry() || seen > bound.unpacked() - total)
                            throw new IOException("Actual bytes exceed archive limit");
                        crc.update(buffer, 0, n);
                    }
                }
                if (seen != expected || crc.getValue() != entry.getCrc())
                    throw new IOException("Entry size or CRC mismatch");
                total += seen;
            }
            if (!names.contains("pack.mcmeta")) throw new IOException("Missing pack metadata");
        }
    }
}
