package dev.moddedmc.companion.rig;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class DragonCameraTest {
    @Test
    void sylvestriaUsesTheFlightControllerAfterGroundRecovery() {
        assertFalse(DragonCamera.sylvestriaAirOrWater("", false));
        assertFalse(DragonCamera.sylvestriaAirOrWater("animation.sylvestria.landed", false));
        assertFalse(DragonCamera.sylvestriaAirOrWater("animation.sylvestria.feather_flare", false));
        assertTrue(DragonCamera.sylvestriaAirOrWater("", true));
        for (String action : new String[]{"takeoff", "fly_glide", "clawing_air", "feather_flare_air", "landing"}) {
            assertTrue(DragonCamera.sylvestriaAirOrWater("animation.sylvestria." + action, false));
        }
    }

    @Test
    void mountedZoomBlendsFromEightToTwelveAndDoesNotAccumulateInFirstPerson() {
        var p = DragonCamera.profile("sylvestria");
        assertEquals(8f, p.ground());
        assertEquals(12f, p.air());
        assertEquals(5.5f, p.bank());
        var blend = new DragonCamera.DetachedBlend(p.ground(), p.groundHeight());
        assertEquals(8f, blend.sample(false, 10, p.air(), 0, 0, 0, p.zoomRate()).zoom());
        assertEquals(8.2f, blend.sample(true, 100, p.air(), 0, 0, 0, p.zoomRate()).zoom(), .0001f);
        assertEquals(8.2f, blend.sample(false, 9999999, p.air(), 0, 0, 0, p.zoomRate()).zoom(), .0001f);
        var bear = DragonCamera.profile("hakuguma");
        assertEquals(7f, bear.ground());
        assertEquals(7f, bear.air());
        assertEquals(0f, bear.bank());
        assertNull(DragonCamera.profile("unrelated"));
    }
}
