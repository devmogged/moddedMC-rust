package dev.moddedmc.companion;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.function.Consumer;
import java.util.function.LongSupplier;

/** One connection; several bounded missing assets may be on the wire before the first reply. */
final class GamePackFetch {
    private final Object owner;
    private final Consumer<byte[]> send;
    private final LongSupplier clock;
    private final RequestBudget budget;
    private int nextId;

    // Keep tiny cache misses from monopolizing a fast connection. The initial
    // window can leave at once; slow links replenish while their replies travel.
    static final class RequestBudget {
        static final long INTERVAL = TimeUnit.SECONDS.toNanos(1) / 128;
        static final long CAPACITY = PackCache.WINDOW_OBJECTS * INTERVAL;
        private long credit = CAPACITY;
        private long previous;

        RequestBudget(long now) { previous = now; }

        // Called under the transport lock. Zero spends a token; a positive
        // result is the minimum wait before trying again and spends nothing.
        long claimOrWait(long now) {
            long elapsed = now - previous;
            if (elapsed > 0) {
                credit = Math.min(CAPACITY, credit + Math.min(elapsed, CAPACITY));
                previous = now;
            }
            if (credit < INTERVAL) return INTERVAL - credit;
            credit -= INTERVAL;
            return 0;
        }
    }
    private boolean closed;
    private final Map<String, Pending> byKey = new HashMap<>();
    private final Map<Integer, Pending> byId = new HashMap<>();

    static final long SESSION_NANOS = TimeUnit.MINUTES.toNanos(20);
    static final long NO_PROGRESS_NANOS = TimeUnit.SECONDS.toNanos(20);

    // Local disk work between windows is not a stalled network request. The absolute
    // session budget still applies. While any request is outstanding, only a validated
    // positive-length content frame extends the no-progress budget, never its absolute cap.
    static final class TransferBudget {
        final long absolute, idle;
        private long last;
        private boolean waiting;

        TransferBudget(long absolute, long idle) { this.absolute = absolute; this.idle = idle; }

        void start(long now) {
            if (!waiting) { waiting = true; last = now; }
        }
        void pause() { waiting = false; }
        long remaining(long now) {
            return Math.min(absolute - now, waiting ? idle - (now - last) : idle);
        }
        // A fully received, validated sibling is not waiting for the network while a
        // slower disk writes the preceding entry. Its absolute session limit still applies.
        long resultRemaining(long now, boolean received) {
            return received ? absolute - now : remaining(now);
        }
        void content(int bytes, long now) {
            if (bytes > 0 && waiting && remaining(now) > 0) last = now;
        }
    }

    private record Pending(PackFrames.Request request, PackFrames.Assembly assembly,
                           CompletableFuture<byte[]> result, int expectedSize, TransferBudget budget) {}

    GamePackFetch(Object owner, Consumer<byte[]> send) {
        this(owner, send, System::nanoTime);
    }

    GamePackFetch(Object owner, Consumer<byte[]> send, LongSupplier clock) {
        this.owner = owner;
        this.send = send;
        this.clock = clock;
        this.budget = new RequestBudget(clock.getAsLong());
    }

    boolean owns(Object connection) { return owner == connection; }

    PackCache.Prefetch window(long deadline, long objectTimeout) {
        return window(deadline, objectTimeout, null);
    }

    PackCache.Prefetch window(long deadline, long objectTimeout, PackCache.ArchiveOffer archive) {
        var transfer = new TransferBudget(deadline, objectTimeout);
        return new PackCache.Prefetch() {
            public void prepare(List<PackCache.Missing> missing) throws IOException {
                if (missing.isEmpty()) return;
                if (deadline - clock.getAsLong() <= 0) throw new IOException("Game resource pack deadline elapsed");
                for (var asset : missing) request(asset.key(), asset.size(), transfer);
            }
            public InputStream open(String key) throws IOException {
                return openVerified(key, -1);
            }
            public InputStream openVerified(String key, int expectedSize) throws IOException {
                return fetch(key, transfer, expectedSize);
            }
            public PackCache.ArchiveOffer archiveOffer() { return archive; }
            public InputStream openArchiveSlice(String hash, int index, int expectedSize) throws IOException {
                if (archive == null || index < 0 || index >= PackFrames.MAX_ARCHIVE_BYTES / PackFrames.ARCHIVE_SLICE_BYTES)
                    throw new IOException("Unnegotiated pack archive slice");
                int remaining = archive.bytes() - index * PackFrames.ARCHIVE_SLICE_BYTES;
                if (remaining <= 0 || expectedSize != Math.min(remaining, PackFrames.ARCHIVE_SLICE_BYTES))
                    throw new IOException("Invalid pack archive slice size");
                return fetch("archive/" + hash + "/" + index, transfer, expectedSize);
            }
            public void endWindow() { discardWindow(); }
        };
    }

    WholePackZip.Slices wholeWindow(long deadline, WholePackZip.Offer offer) {
        var transfer = new TransferBudget(deadline, NO_PROGRESS_NANOS);
        return new WholePackZip.Slices() {
            public InputStream open(String digest, int index, int expectedSize) throws IOException {
                if (!offer.sha256().equals(digest) || index < 0
                        || index >= PackFrames.MAX_WHOLE_ZIP_BYTES / PackFrames.ARCHIVE_SLICE_BYTES)
                    throw new IOException("Unnegotiated whole ZIP slice");
                int remaining = offer.bytes() - index * PackFrames.ARCHIVE_SLICE_BYTES;
                if (remaining <= 0 || expectedSize != Math.min(remaining, PackFrames.ARCHIVE_SLICE_BYTES))
                    throw new IOException("Invalid whole ZIP slice size");
                return fetch("whole/" + digest + "/" + index, transfer, expectedSize);
            }
            public void close() { discardWindow(); }
        };
    }

    private void discardWindow() {
        synchronized (this) {
            for (var item : byId.values()) {
                item.budget().pause();
                item.result().cancel(false);
            }
            byKey.clear();
            byId.clear();
        }
    }

    private Pending request(String key, int expectedSize, TransferBudget transfer) throws IOException {
        final Pending item;
        synchronized (this) {
            while (true) {
                if (closed) throw new IOException("Game resource pack connection is not available");
                var existing = byKey.get(key);
                if (existing != null) return existing;
                if (byId.size() >= PackCache.WINDOW_OBJECTS || nextId == Integer.MAX_VALUE)
                    throw new IOException("Game resource pack request window exceeded");
                long now = clock.getAsLong();
                long remaining = transfer.remaining(now);
                if (remaining <= 0) throw new IOException("Game resource pack deadline elapsed");
                long delay = budget.claimOrWait(now);
                if (delay == 0) break;
                // Only the cache worker waits. The network listener may freely
                // receive responses or signal a disconnect meanwhile.
                try {
                    TimeUnit.NANOSECONDS.timedWait(this, Math.min(remaining, delay));
                } catch (InterruptedException error) {
                    Thread.currentThread().interrupt();
                    throw new IOException("Interrupted while requesting game resources", error);
                }
            }
            var request = PackFrames.request(++nextId, key);
            transfer.start(clock.getAsLong());
            item = new Pending(request, new PackFrames.Assembly(request), new CompletableFuture<>(), expectedSize, transfer);
            byId.put(request.id(), item);
            byKey.put(key, item);
        }
        try {
            send.accept(item.request().encode());
            return item;
        } catch (RuntimeException error) {
            close();
            throw new IOException("Could not request required game resources", error);
        }
    }

    InputStream fetch(String key, long timeoutNanos) throws IOException {
        if (timeoutNanos <= 0) throw new IOException("Game resource pack deadline elapsed");
        return fetch(key, new TransferBudget(clock.getAsLong() + timeoutNanos, timeoutNanos), -1);
    }

    private InputStream fetch(String key, TransferBudget transfer, int expectedSize) throws IOException {
        var current = request(key, expectedSize, transfer);
        try {
            while (true) {
                long remaining;
                synchronized (this) {
                    long now = clock.getAsLong();
                    remaining = current.budget().resultRemaining(now, current.result().isDone());
                }
                if (remaining <= 0) throw new IOException("Required game resource transfer timed out");
                try {
                    return new ByteArrayInputStream(current.result().get(remaining, TimeUnit.NANOSECONDS));
                } catch (TimeoutException ignored) {
                    // A validated content frame may have advanced the no-progress deadline.
                }
            }
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            throw new IOException("Interrupted while receiving required game resources", error);
        } catch (ExecutionException error) {
            if (error.getCause() instanceof IOException failure) throw failure;
            throw new IOException("Required game resources failed to load", error);
        } finally {
            synchronized (this) {
                byKey.remove(key, current);
                byId.remove(current.request().id(), current);
                pauseIfNetworkDone(current.budget());
            }
        }
    }

    // Completed lookahead bodies remain addressable until ZIP assembly consumes them;
    // retaining one in a window is not an outstanding network request.
    private void pauseIfNetworkDone(TransferBudget transfer) {
        for (var item : byId.values()) {
            if (item.budget() == transfer && !item.result().isDone()) return;
        }
        transfer.pause();
    }

    synchronized void receive(byte[] bytes) {
        if (closed) return;
        if (bytes.length < Integer.BYTES) {
            var error = new IOException("Truncated game resource response");
            for (var item : byId.values()) {
                item.result().completeExceptionally(error);
                item.budget().pause();
            }
            return;
        }
        var frame = ByteBuffer.wrap(bytes);
        var current = byId.get(frame.getInt());
        if (current == null || current.result().isDone()) return;
        try {
            if (bytes.length < PackFrames.HEADER_BYTES) throw new IOException("Truncated pack frame");
            int total = frame.getInt();
            // Reject a mismatched announcement before allocating aggregate in-flight bodies.
            if (total >= 0 && current.expectedSize() >= 0 && total != current.expectedSize())
                throw new IOException("Pack frame differs from advertised asset size");
            long now = clock.getAsLong();
            if (current.budget().remaining(now) <= 0) throw new IOException("Required game resource transfer timed out");
            byte[] body = current.assembly().append(bytes);
            current.budget().content(bytes.length - PackFrames.HEADER_BYTES, now);
            if (body != null) {
                current.result().complete(body);
                pauseIfNetworkDone(current.budget());
            }
        } catch (IOException error) {
            current.result().completeExceptionally(error);
            pauseIfNetworkDone(current.budget());
        }
    }

    synchronized void close() {
        closed = true;
        notifyAll();
        var error = new IOException("Disconnected during the required game resource transfer");
        for (var current : byId.values()) current.result().completeExceptionally(error);
        byId.clear();
        byKey.clear();
    }
}
