package dev.moddedmc.companion.rig;

import static org.junit.jupiter.api.Assertions.*;
import org.junit.jupiter.api.Test;

final class MountedModeNoticeTest {
    @Test void onlyGenuineSameMountChangesShowTheNotice() {
        var n = new MountedModeNotice();
        n.sample((byte)0, 1);
        assertFalse(n.showing(1));
        n.sample((byte)0, 300);
        assertNull(n.frame(301,320,180,58));
        n.sample((byte)1, 400);
        assertTrue(n.secondary());
        var start = n.frame(400,320,180,58);
        assertEquals(330,start.x());
        assertEquals(50,start.y());
        assertEquals(0,start.background());
        n.sample((byte)1, 450); // repeated tag or refused toggle must not reset lifetime
        var steady = n.frame(600,320,180,58);
        assertEquals(240,steady.x());
        assertEquals(0x90000000,steady.background());
        assertEquals(0xff555555,steady.border());
        assertEquals(0xffffffff,steady.text());
        assertTrue(n.frame(3725,320,180,58).x()>steady.x());
        assertNull(n.frame(3850,320,180,58));
        n.sample((byte)0,4000);
        assertFalse(n.secondary());
        assertTrue(n.showing(4050));
        var prefs = new MountedHudState.Visibility();
        assertTrue(prefs.toggle("saintsdragons:toggle_dragon_ui", java.util.Set.of("saintsdragons:toggle_dragon_ui")));
        assertFalse(prefs.visible("saintsdragons:toggle_dragon_ui"));
        assertTrue(n.showing(4050)); // original mode notice precedes the F4 visibility gate
        n.sample((byte)3,4100); assertFalse(n.showing(4100));
        n.sample((byte)1,4150); assertFalse(n.showing(4150)); // baseline after missing/invalid data
        n.sample((byte)0,4200); assertTrue(n.showing(4200)); n.sample(null,4300);
        assertFalse(n.showing(4300));
        assertFalse(new MountedModeNotice().showing(4300));
    }
}
