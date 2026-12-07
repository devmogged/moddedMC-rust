package dev.moddedmc.companion.rig;

import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

class RigSoundKeyTest {
    @Test
    void resolvesTheEffectOfEachReachedKeyframeInItsRigNamespace() {
        // GeckoLib owns the clock; the callback receives the effect at each timestamp.
        var frames = JsonParser.parseString("""
                {"0.0":{"effect":"roar"},"0.375":{"effect":"bite"},
                 "1.25":{"effect":"other:wing"}}
                """).getAsJsonObject();
        assertEquals("example:roar", RigSoundKey.resolve("example", "dragon",
                frames.getAsJsonObject("0.0").get("effect").getAsString()));
        assertEquals("example:bite", RigSoundKey.resolve("example", "dragon",
                frames.getAsJsonObject("0.375").get("effect").getAsString()));
        assertEquals("other:wing", RigSoundKey.resolve("example", "dragon",
                frames.getAsJsonObject("1.25").get("effect").getAsString()));
        assertNull(RigSoundKey.resolve("example", "dragon", ""));
    }

    @Test
    void ivyActionKeysAreLocalButDragonEntityCuesRemainServerOwned() {
        assertEquals("saintsdragons:ivy_left_jab",
                RigSoundKey.resolve("saintsdragons", "entity/ivy_oleander", "ivy_left_jab"));
        assertEquals("saintsdragons:ivy_trade_start",
                RigSoundKey.resolve("saintsdragons", "entity/ivy_oleander", "ivy_trade_start"));
        assertNull(RigSoundKey.resolve("saintsdragons", "entity/ignivorus", "ignivorus_roar"));
        assertNull(RigSoundKey.resolve("saintsdragons", "entity/raevyx", "raevyx_dash"));
        assertNull(RigSoundKey.resolve("saintsdragons", "entity/ivy_oleander", "ivy_sword_jab_swing"));
        assertNull(RigSoundKey.resolve("saintsdragons", "entity/baby_cindervane", "cindervane_die"));
        assertEquals("saintsdragons:cindervane_flap",
                RigSoundKey.resolve("saintsdragons", "entity/cindervane", "flap_alt"));
        assertEquals("saintsdragons:raevyx_step",
                RigSoundKey.resolve("saintsdragons", "entity/raevyx", "raevyx_step"));
        assertEquals("minecraft:entity.generic.eat",
                RigSoundKey.resolve("saintsdragons", "entity/ignivorus", "minecraft:entity.generic.eat"));
    }

    @Test
    void releasedIgnivorusAndVolitansFootstepsAreLocal() {
        // Both keys are registered sound events in 0.9.88, not vocal callbacks.
        assertEquals("saintsdragons:ignivorus_step",
                RigSoundKey.resolve("saintsdragons", "entity/ignivorus", "ignivorus_step"));
        assertEquals("saintsdragons:volitans_step",
                RigSoundKey.resolve("saintsdragons", "entity/volitans", "volitans_step"));
    }

    @Test
    void ivyRecoveryAndCombatCuesUseTheirReleasedCooldowns() {
        assertEquals(3, RigSoundKey.ivyCooldown("ivy_left_jab"));
        assertEquals(4, RigSoundKey.ivyCooldown("ivy_right_hook"));
        assertEquals(5, RigSoundKey.ivyCooldown("ivy_orthodox_throw_projectiles"));
        assertEquals(8, RigSoundKey.ivyCooldown("ivy_drink"));
        assertEquals(20, RigSoundKey.ivyCooldown("ivy_trade_start"));
    }
}
