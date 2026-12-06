package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;

final class CustomEffectsTest {
    private static final String SHOCK = "createaddition:shocking";

    @AfterEach
    void clear() {
        CustomEffects.clear();
    }

    @Test
    void projectsPackIdentityAndLiveEffectFlags() {
        CustomEffects.apply(snapshot("""
                {"id":"createaddition:shocking","duration":80,"amplifier":2,
                 "ambient":true,"particles":false,"icon":true}
                """), 100);

        var effect = CustomEffects.active(100).getFirst();
        assertEquals(SHOCK, effect.id().toString());
        assertEquals(80, effect.duration());
        assertEquals(2, effect.amplifier());
        assertTrue(effect.ambient());
        assertFalse(effect.particles());
        assertTrue(effect.icon());
        assertEquals("effect.createaddition.shocking", effect.translationKey());
        assertEquals("createaddition:textures/mob_effect/shocking.png", effect.texture().toString());
    }

    @Test
    void durationCountsDownAndSnapshotsRemoveOrExpireEffects() {
        CustomEffects.apply(snapshot("""
                {"id":"abi_effects:shock","duration":40,"amplifier":0,
                 "ambient":false,"particles":true,"icon":true}
                """), 10);
        assertEquals(39, CustomEffects.active(11).getFirst().duration());

        CustomEffects.apply("{\"version\":1,\"effects\":[]}".getBytes(StandardCharsets.UTF_8), 12);
        assertTrue(CustomEffects.active(12).isEmpty());

        CustomEffects.apply(snapshot("""
                {"id":"abi_effects:shock","duration":2,"amplifier":0,
                 "ambient":false,"particles":true,"icon":true}
                """), 20);
        assertTrue(CustomEffects.active(22).isEmpty());
    }

    private static byte[] snapshot(String effect) {
        return ("{\"version\":1,\"effects\":[" + effect + "]}").getBytes(StandardCharsets.UTF_8);
    }
}
