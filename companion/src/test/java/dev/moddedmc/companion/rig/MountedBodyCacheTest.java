package dev.moddedmc.companion.rig;

import java.util.UUID;
import static org.junit.jupiter.api.Assertions.*;
import org.junit.jupiter.api.Test;

final class MountedBodyCacheTest {
    private static final class World {
        int scans, reads;
        MountedBodyCache.Body display;
        int actual;
        boolean linked = true;
        Integer find(MountedBodyCache<Integer> cache, UUID mount, long tick) {
            return cache.find(this, mount, tick, saved -> {
                reads++;
                return linked && saved.equals(display) ? actual : null;
            }, () -> {
                scans++;
                return linked && display != null ? new MountedBodyCache.Found<>(display, actual) : null;
            });
        }
    }

    @Test void boundedMissesAndDelayedTracking() {
        var world = new World(); var cache = new MountedBodyCache<Integer>();
        var mount = new UUID(0, 4);
        for (int tick = 0; tick < 100; tick++) assertNull(world.find(cache, mount, tick));
        assertEquals(5, world.scans);
        world.display = new MountedBodyCache.Body(7, new UUID(0, 70));
        world.actual = 3;
        assertEquals(3, world.find(cache, mount, 100).intValue());
        for (int tick = 101; tick < 201; tick++) {
            world.actual = tick;
            assertEquals(tick, world.find(cache, mount, tick).intValue());
        }
        assertEquals(6, world.scans);
        assertEquals(100, world.reads);
        world.display = null;
        assertNull(world.find(cache, mount, 201));
        world.display = new MountedBodyCache.Body(9, new UUID(0, 90));
        assertNull(world.find(cache, mount, 220));
        assertEquals(200, world.find(cache, mount, 221).intValue());
        assertEquals(8, world.scans);
    }

    @Test void idReuseInvalidationWorldVehicleReloadAndBackwardsTime() {
        var cache = new MountedBodyCache<Integer>();
        var first = new World(); var second = new World();
        var mount = new UUID(0, 1); var nextMount = new UUID(0, 2);
        first.display = new MountedBodyCache.Body(7, new UUID(0, 70));
        first.actual = 1;
        assertEquals(1, first.find(cache, mount, 100).intValue());
        first.display = new MountedBodyCache.Body(7, new UUID(0, 71)); first.actual = 2;
        assertEquals(2, first.find(cache, mount, 101).intValue());
        assertEquals(2, first.scans);
        first.linked = false;
        assertNull(first.find(cache, mount, 102));
        assertNull(first.find(cache, mount, 103));
        assertEquals(3, first.scans);
        first.linked = true;
        assertEquals(2, first.find(cache, nextMount, 103).intValue());
        assertEquals(4, first.scans);
        assertNull(second.find(cache, nextMount, 103));
        second.display = new MountedBodyCache.Body(7, new UUID(0, 71)); second.actual = 5;
        assertNull(second.find(cache, nextMount, 104));
        cache.clear(); // actual resource reload/disconnect/dismount callback
        assertEquals(5, second.find(cache, nextMount, 104).intValue());
        second.display = null;
        assertNull(second.find(cache, nextMount, 105));
        second.display = new MountedBodyCache.Body(8, new UUID(0, 80));
        assertEquals(5, second.find(cache, nextMount, 3).intValue());
        assertEquals(4, second.scans);
    }
}
