package dev.moddedmc.companion;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.function.Consumer;

/** One in-flight configuration object per connection, used from the vanilla pack worker. */
final class GamePackFetch {
    private final Object owner;
    private final Consumer<byte[]> send;
    private int nextId;
    private boolean closed;
    private Pending pending;

    private record Pending(PackFrames.Assembly assembly, CompletableFuture<byte[]> result) {}

    GamePackFetch(Object owner, Consumer<byte[]> send) {
        this.owner = owner;
        this.send = send;
    }

    boolean owns(Object connection) {
        return owner == connection;
    }

    InputStream fetch(String key, long timeoutNanos) throws IOException {
        if (timeoutNanos <= 0) throw new IOException("Game resource pack deadline elapsed");
        final PackFrames.Request request;
        final Pending current;
        synchronized (this) {
            if (closed || pending != null || nextId == Integer.MAX_VALUE)
                throw new IOException("Game resource pack connection is not available");
            request = PackFrames.request(++nextId, key);
            current = new Pending(new PackFrames.Assembly(request), new CompletableFuture<>());
            pending = current;
        }
        try {
            send.accept(request.encode());
            return new ByteArrayInputStream(current.result().get(timeoutNanos, TimeUnit.NANOSECONDS));
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            throw new IOException("Interrupted while receiving required game resources", error);
        } catch (TimeoutException error) {
            throw new IOException("Required game resource transfer timed out", error);
        } catch (ExecutionException error) {
            if (error.getCause() instanceof IOException failure) throw failure;
            throw new IOException("Required game resources failed to load", error);
        } catch (RuntimeException error) {
            throw new IOException("Could not request required game resources", error);
        } finally {
            synchronized (this) {
                if (pending == current) pending = null;
            }
        }
    }

    synchronized void receive(byte[] bytes) {
        var current = pending;
        if (closed || current == null || current.result().isDone()) return;
        try {
            byte[] body = current.assembly().append(bytes);
            if (body != null) current.result().complete(body);
        } catch (IOException error) {
            current.result().completeExceptionally(error);
        }
    }

    synchronized void close() {
        closed = true;
        if (pending != null)
            pending.result().completeExceptionally(new IOException("Disconnected during the required game resource transfer"));
    }
}
