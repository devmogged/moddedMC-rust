package dev.moddedmc.companion.ponder;

import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class PonderPartAnimationTest {
    private static PonderPartAnimation animation(String json) {
        return PonderPartAnimation.parse(JsonParser.parseString(json).getAsJsonObject());
    }

    private static void data(PonderPartAnimation animation, String json) {
        animation.update(JsonParser.parseString(json).getAsJsonObject());
    }

    @Test
    void pulseIsInactiveUntilEnabledAndRetainsPhaseOnFacingChange() {
        var a = animation("""
                {"orientation":[0,0,0.70710678,0.70710678],
                 "motion":{"kind":"pulse","enabled":"Active","speed":"Speed","amplitude":0.1,
                           "rate":0.1,"minimum_speed":32,"speed_divisor":32},
                 "parts":[{"name":"lower","model":"test:part","offset":[0,-0.25,0],"phase":6},
                          {"name":"upper","model":"test:part","offset":[0,0.25,0]}]}
                """);
        assertEquals(1f, a.poses(10, 1).getFirst().scale());
        data(a, "{\"Speed\":64,\"Active\":true}");
        var before = a.poses(10, 1);
        assertEquals(1 + .1 * Math.sin(3.2), before.getFirst().scale(), 2e-5);
        assertEquals(1 + .1 * Math.sin(2), before.getLast().scale(), 2e-5);
        assertEquals(.25f, before.getFirst().offset().x, 1e-6f);
        a.orient(JsonParser.parseString("{\"orientation\":[0,0,-0.70710678,0.70710678]}").getAsJsonObject());
        assertEquals(-.25f, a.poses(10, 1).getFirst().offset().x, 1e-6f);
        assertEquals(before.getFirst().scale(), a.poses(10, 1).getFirst().scale());
    }

    @Test
    void chaseInterpolatesAboutPivotAndUsesTruncatedRgb() {
        var a = animation("""
                {"motion":{"kind":"chase","value":"State","maximum":15,"factor":0.2},
                 "parts":[{"name":"handle","model":"test:handle","degrees":[90,0,0],"pivot":[0,-0.4375,0]},
                          {"name":"indicator","model":"test:indicator","start_color":2884352,"end_color":13434880}]}
                """);
        data(a, "{\"State\":15}");
        a.tick();
        var poses = a.poses(0, .5f);
        var handle = poses.getFirst();
        assertEquals(.1f, handle.progress(), 1e-6f);
        assertEquals(-.4375 * (1 - Math.cos(Math.PI / 20)), handle.offset().y, 1e-6);
        assertEquals(.4375 * Math.sin(Math.PI / 20), handle.offset().z, 1e-6);
        assertEquals(0x3c0200, poses.getLast().tint());
        data(a, "{\"State\":0}");
        a.tick();
        assertEquals(.16f, a.poses(0, 1).getFirst().progress(), 1e-6f);
    }

    @Test
    void virtualTimerHoldsConnectionAndUsesSquaredExtensionDuringRetraction() {
        var a = animation("""
                {"motion":{"kind":"timer","timer":"Timer","distance":"Distance","ramp":4,"timeout":60},
                 "parts":[{"name":"middle","model":"test:middle","active_model":"test:powered",
                           "offset":[0,0.375,0],"travel":[0,0.5,0]}]}
                """);
        assertEquals(.375f, a.poses(0, 1).getFirst().offset().y);
        data(a, "{\"Timer\":40,\"Distance\":1}");
        a.tick();
        assertEquals(.125f, a.poses(0, .5f).getFirst().extension(), 1e-6f);
        for (int i = 0; i < 80; i++) a.tick();
        var connected = a.poses(0, 1).getFirst();
        assertTrue(connected.active());
        assertEquals("test:powered", connected.model().toString());
        assertEquals(.625f, connected.offset().y);
        data(a, "{\"Timer\":3}");
        a.tick();
        assertEquals(.125f, a.poses(0, 1).getFirst().extension());
        assertFalse(a.poses(0, 1).getFirst().active());
        a.tick();
        a.tick();
        assertEquals(0f, a.poses(0, 1).getFirst().extension());
    }

    @Test
    void bearingTurnsOnlyItsHeadAndKineticSpinOnlyItsInputShaft() {
        var a = animation("""
                {"static_overlay":true,"motion":{"kind":"bearing"},
                 "parts":[{"name":"head","model":"test:head","degrees":[0,360,0]},
                          {"name":"shaft","model":"test:shaft","degrees":[0,360,0],"kinetic":true,
                           "orientation":[0.70710678,0,0,0.70710678]}]}
                """);
        assertTrue(a.staticOverlay());
        var poses = a.poses(0, 1, (float)(Math.PI / 2), 0);
        assertEquals(.25f, poses.getFirst().progress(), 1e-6f);
        assertEquals(Math.sqrt(.5), poses.getFirst().rotation().y, 1e-6f);
        assertEquals(0f, poses.getLast().progress());
        assertEquals(Math.sqrt(.5), poses.getLast().rotation().x, 1e-6f);
        assertEquals(0f, poses.getLast().rotation().y, 1e-6f);
        var next = a.poses(0, 1, 0, (float)Math.PI);
        assertEquals(0f, next.getFirst().rotation().y, 1e-6f);
        assertEquals(.5f, next.getLast().progress(), 1e-6f);
        assertEquals(Math.sqrt(.5), next.getLast().rotation().y, 1e-6f);
    }

    @Test
    void rejectsDuplicateNamesAndUnboundedMotion() {
        assertThrows(IllegalArgumentException.class, () -> animation("""
                {"motion":{"kind":"chase","value":"x","factor":2},
                 "parts":[{"name":"a","model":"test:a"}]}
                """));
        assertThrows(IllegalArgumentException.class, () -> animation("""
                {"motion":{"kind":"chase","value":"x"},
                 "parts":[{"name":"a","model":"test:a"},{"name":"a","model":"test:b"}]}
                """));
    }
}
