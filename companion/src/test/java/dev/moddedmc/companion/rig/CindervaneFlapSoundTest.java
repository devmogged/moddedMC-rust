package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class CindervaneFlapSoundTest {
    @Test
    void animationFlapsUseTheProfileKeyAndAgeSpecificSound() {
        assertEquals("cindervane_flap", CindervaneFlapSound.key("cindervane_flap", true));
        assertEquals("cindervane_flap", CindervaneFlapSound.key("cindervane_flap_alt", false));
        assertNull(CindervaneFlapSound.key("cindervane_flap_alt", true));
        assertEquals("cindervane_flap", CindervaneFlapSound.key("flap_alt", true));
        assertEquals("cindervane_step", CindervaneFlapSound.key("cindervane_step", false));
        assertEquals(0.6f, CindervaneFlapSound.volume(true), 1e-6);
        assertEquals(1.1f, CindervaneFlapSound.volume(false), 1e-6);
        assertEquals(0.93f, CindervaneFlapSound.pitch(0f), 1e-6);
        assertEquals(0.98f, CindervaneFlapSound.pitch(0.5f), 1e-6);
        assertEquals(1.03f, CindervaneFlapSound.pitch(1f), 1e-6);
    }
}
