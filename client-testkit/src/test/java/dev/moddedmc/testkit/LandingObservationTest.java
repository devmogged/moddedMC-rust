package dev.moddedmc.testkit;

import static org.junit.jupiter.api.Assertions.*;
import org.junit.jupiter.api.Test;

class LandingObservationTest {
    private static LandingObservation drop(boolean crouch) {
        var t = new LandingObservation(2.5, 151.5625, 0.5, crouch);
        // A grounded sample at the previous pad must not count as the drop.
        t.sample(0.5, 151.5, 0.5, false);
        for (double h : new double[]{6., 5.4, 4.6, 3.7, 2.7, 1.6, 0.4, 0.})
            t.sample(2.5, t.floor + h, 0.5, crouch);
        return t;
    }
    @Test void preservesAnEarlyReboundEvenAfterSettling() {
        var t = drop(false);
        for (double h : new double[]{0.35, 0.65, 0.9, 0.72, 0.4, 0.})
            t.sample(2.5, t.floor + h, 0.5, false);
        for (int i = 0; i < 40; i++) t.sample(2.5, t.floor, 0.5, false);
        assertTrue(t.done()); assertNull(t.error()); assertEquals(28, t.observedTicks());
        assertEquals(0.9, t.peakRise(), 1e-8); assertEquals(t.floor, t.contactY());
    }
    @Test void continuousCrouchedLandingHasNoRebound() {
        var t = drop(true);
        for (int i = 0; i < 27; i++) t.sample(2.5, t.floor, 0.5, true);
        assertFalse(t.done()); t.sample(2.5, t.floor, 0.5, true);
        assertTrue(t.done()); assertNull(t.error()); assertEquals(0, t.peakRise());
    }
    @Test void rejectsLateSneakWrongLaneAndTeleport() {
        var released = drop(true); released.sample(2.5,released.floor,0.5,false);
        var lane = drop(false); lane.sample(3.5,lane.floor,0.5,false);
        var discontinuity = drop(false); discontinuity.sample(2.5,discontinuity.floor+3,0.5,false);
        assertNotNull(released.error()); assertNotNull(lane.error()); assertNotNull(discontinuity.error());
    }
    @Test void aCrouchAppliedOnlyOnLandingIsNotACrouchedFall() {
        var t = new LandingObservation(1, 100, 1, true);
        t.sample(1, 106, 1, false);
        t.sample(1, 105, 1, true);
        assertTrue(t.done()); assertNotNull(t.error());
    }
    @Test void stationaryOrMissedFloorCannotPass() {
        var t = new LandingObservation(2.5, 151.5625, 0.5, false);
        for (int i = 0; i < 200; i++) t.sample(2.5,t.floor,0.5,false);
        assertNotNull(t.error());
        var miss = new LandingObservation(0, 100, 0, false);
        for (double y : new double[]{103.,102.,101.,100.4,99.9}) miss.sample(0,y,0,false);
        assertNotNull(miss.error());
    }
}
