package dev.moddedmc.companion.rig;

import java.util.UUID;
import java.util.function.Function;
import java.util.function.Supplier;

/** One local rider. Cache only identity, never energy, seat eligibility, or other gameplay data. */
final class MountedBodyCache<T> {
    static final int RETRY_TICKS = 20;
    record Body(int id, UUID uuid) {}
    record Found<T>(Body body, T value) {}
    private Object world;
    private UUID mount;
    private Body body;
    private long lastTick, nextScan;

    void clear() {
        world = null;
        mount = null;
        body = null;
        nextScan = Long.MIN_VALUE;
    }

    T find(Object currentWorld, UUID currentMount, long tick, Function<Body,T> read,
            Supplier<Found<T>> discover) {
        if (world != currentWorld || !currentMount.equals(mount) || tick < lastTick) {
            clear();
            world = currentWorld;
            mount = currentMount;
        }
        lastTick = tick;
        if (body != null) {
            T current = read.apply(body);
            if (current != null) return current;
            // Body disappeared, changed UUID/model, or is no longer linked. Try its replacement now.
            body = null;
            nextScan = Long.MIN_VALUE;
        }
        if (tick < nextScan) return null;
        var found = discover.get();
        if (found == null) {
            nextScan = tick + RETRY_TICKS;
            return null;
        }
        body = found.body();
        return found.value();
    }
}
