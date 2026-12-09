package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import java.nio.charset.StandardCharsets;
import java.util.UUID;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

final class TrackedCustomEffectsTest {
    private static final UUID UUID_A = UUID.fromString("00000000-0000-0000-0000-000000000001");
    private static final UUID UUID_B = UUID.fromString("00000000-0000-0000-0000-000000000002");
    private static final Identifier EFFECT = Identifier.parse("probe:irradiated");
    private static final String ENTRY = "{\"id\":\"probe:irradiated\",\"duration\":40,\"amplifier\":3}";

    @Test
    void rejectsMalformedOrOutOfRangeSnapshotsWithoutLosingPreviousState() {
        assertNotNull(snapshot(UUID_A, ENTRY));
        assertNull(snapshot(UUID_A, ENTRY + "," + ENTRY));
        assertNull(snapshot(UUID_A, ENTRY.replace("40", "-2")));
        assertNull(snapshot(UUID_A, ENTRY.replace("40", "40.5")));
        assertNull(snapshot(UUID_A, ENTRY.replace("40", "\"40\"")));
        assertNull(snapshot(UUID_A, ENTRY.replace("3}", "256}")));
        assertNull(snapshot(UUID_A, ENTRY.replace("probe:", "minecraft:")));
        assertNull(snapshot(UUID_A, ENTRY.replace("probe:", "")));
        assertNull(TrackedCustomEffects.decode(new byte[65_537]));
    }

    @Test
    void requiresExactEntityInstanceAndUuidAndClearsOnReplacement() {
        var cache = new TrackedCustomEffects.Cache();
        Object first = new Object(), second = new Object();
        cache.apply(snapshot(UUID_A, ENTRY), first, 100);
        assertEquals(3, cache.amplifier(7, UUID_A, first, EFFECT, 101));
        assertEquals(-1, cache.amplifier(7, UUID_B, first, EFFECT, 101));
        assertEquals(-1, cache.amplifier(7, UUID_A, second, EFFECT, 101));
        cache.prune(101, ignored -> null);
        assertEquals(-1, cache.amplifier(7, UUID_A, first, EFFECT, 101));
        cache.apply(snapshot(UUID_B, ENTRY), second, 102);
        assertEquals(3, cache.amplifier(7, UUID_B, second, EFFECT, 102));
        cache.apply(snapshot(UUID_B, ""), second, 103);
        assertEquals(-1, cache.amplifier(7, UUID_B, second, EFFECT, 103));
    }

    @Test
    void finiteDurationAndRefreshLeaseBothExpireIncludingInfiniteEffects() {
        var cache = new TrackedCustomEffects.Cache();
        Object identity = new Object();
        cache.apply(snapshot(UUID_A, ENTRY), identity, 100);
        assertEquals(3, cache.amplifier(7, UUID_A, identity, EFFECT, 139));
        assertEquals(-1, cache.amplifier(7, UUID_A, identity, EFFECT, 140));
        var infinite = snapshot(UUID_A, ENTRY.replace("40", "-1"));
        cache.apply(infinite, identity, 140);
        assertEquals(3, cache.amplifier(7, UUID_A, identity, EFFECT, 185));
        assertEquals(-1, cache.amplifier(7, UUID_A, identity, EFFECT, 186));
        cache.apply(infinite, identity, 180);
        assertEquals(3, cache.amplifier(7, UUID_A, identity, EFFECT, 186));
        assertEquals(-1, cache.amplifier(7, UUID_A, identity, EFFECT, 179));
        cache.clear();
        assertEquals(-1, cache.amplifier(7, UUID_A, identity, EFFECT, 186));
    }

    private static TrackedCustomEffects.Snapshot snapshot(UUID uuid, String effects) {
        return TrackedCustomEffects.decode(("{\"version\":1,\"entity\":7,\"uuid\":\"" + uuid
                + "\",\"effects\":[" + effects + "]}").getBytes(StandardCharsets.UTF_8));
    }
}
