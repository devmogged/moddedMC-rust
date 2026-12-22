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

/** One connection; several bounded missing assets may be on the wire before the first reply. */
final class GamePackFetch {
    private final Object owner;
    private final Consumer<byte[]> send;
    private final RequestBudget budget = new RequestBudget(System.nanoTime());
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

    private record Pending(PackFrames.Request request, PackFrames.Assembly assembly,
                           CompletableFuture<byte[]> result, int expectedSize) {}

    GamePackFetch(Object owner, Consumer<byte[]> send) {
        this.owner = owner;
        this.send = send;
    }

    boolean owns(Object connection) { return owner == connection; }

    PackCache.Prefetch window(long deadline, long objectTimeout) {
        return new PackCache.Prefetch() {
            public void prepare(List<PackCache.Missing> missing) throws IOException {
                if (missing.isEmpty()) return;
                if (deadline - System.nanoTime() <= 0) throw new IOException("Game resource pack deadline elapsed");
                for (var asset : missing) request(asset.key(), asset.size(), deadline);
            }
            public InputStream open(String key) throws IOException {
                return openVerified(key, -1);
            }
            public InputStream openVerified(String key, int expectedSize) throws IOException {
                return fetch(key, Math.min(objectTimeout, deadline - System.nanoTime()), expectedSize);
            }
            public void endWindow() { discardWindow(); }
        };
    }

    private void discardWindow() {
        synchronized (this) {
            for (var item : byId.values()) item.result().cancel(false);
            byKey.clear();
            byId.clear();
        }
    }

    private Pending request(String key, int expectedSize, long deadline) throws IOException {
        final Pending item;
        synchronized (this) {
            while (true) {
                if (closed) throw new IOException("Game resource pack connection is not available");
                var existing = byKey.get(key);
                if (existing != null) return existing;
                if (byId.size() >= PackCache.WINDOW_OBJECTS || nextId == Integer.MAX_VALUE)
                    throw new IOException("Game resource pack request window exceeded");
                long now = System.nanoTime();
                long remaining = deadline - now;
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
            item = new Pending(request, new PackFrames.Assembly(request), new CompletableFuture<>(), expectedSize);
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
        return fetch(key, timeoutNanos, -1);
    }

    private InputStream fetch(String key, long timeoutNanos, int expectedSize) throws IOException {
        if (timeoutNanos <= 0) throw new IOException("Game resource pack deadline elapsed");
        long deadline = System.nanoTime() + timeoutNanos;
        var current = request(key, expectedSize, deadline);
        try {
            return new ByteArrayInputStream(current.result().get(
                    Math.max(0L, deadline - System.nanoTime()), TimeUnit.NANOSECONDS));
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            throw new IOException("Interrupted while receiving required game resources", error);
        } catch (TimeoutException error) {
            throw new IOException("Required game resource transfer timed out", error);
        } catch (ExecutionException error) {
            if (error.getCause() instanceof IOException failure) throw failure;
            throw new IOException("Required game resources failed to load", error);
        } finally {
            synchronized (this) {
                byKey.remove(key, current);
                byId.remove(current.request().id(), current);
            }
        }
    }

    synchronized void receive(byte[] bytes) {
        if (closed) return;
        if (bytes.length < Integer.BYTES) {
            var error = new IOException("Truncated game resource response");
            for (var item : byId.values()) item.result().completeExceptionally(error);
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
            byte[] body = current.assembly().append(bytes);
            if (body != null) current.result().complete(body);
        } catch (IOException error) {
            current.result().completeExceptionally(error);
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
