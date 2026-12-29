package dev.moddedmc.testkit;

import static org.junit.jupiter.api.Assertions.*;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;

class LandingObservationTest {
    private static final double FLOOR = 151.5625;

    private static LandingObservation.Sample sample(long tick, double x, double h, double z,
            double velocityY, boolean grounded, boolean held, boolean sneaking, boolean crouching) {
        return new LandingObservation.Sample(tick, x, FLOOR + h, z, velocityY,
                grounded, held, sneaking, crouching);
    }

    private static void next(LandingObservation observation, double h, double velocityY,
            boolean grounded, boolean sneak) {
        var samples = observation.snapshot().samples();
        long tick = samples.isEmpty() ? 100 : samples.getLast().tick() + 1;
        observation.sample(sample(tick, 2.5, h, 0.5, velocityY, grounded, sneak, sneak, sneak));
    }

    private static LandingObservation drop(boolean sneak) {
        var observation = new LandingObservation(2.5, FLOOR, 0.5, sneak);
        // Preceding pad is recorded but cannot start or qualify the fall.
        observation.sample(sample(100, 0.5, 0, 0.5, 0, true, false, false, false));
        double[] heights = {6., 5.4, 4.6, 3.7, 2.7, 1.6, 0.4, 0.};
        for (int i = 0; i < heights.length; i++) {
            observation.sample(sample(101 + i, 2.5, heights[i], 0.5, i == 7 ? 0 : -0.5,
                    sneak && i == 7, sneak, sneak, sneak && i > 0));
        }
        return observation;
    }

    @Test void recordsEveryTickAndEarlyReboundWithoutInventingGroundedOrVelocity() {
        var observation = drop(false);
        next(observation, 0.35, 0.40, false, false);
        next(observation, 0.65, 0.68, false, false);
        next(observation, 0.90, 0.1, false, false);
        next(observation, 0.72, -0.18, false, false);
        next(observation, 0.4, -0.3, false, false);
        next(observation, 0, 0, true, false);
        for (int i = 0; i < 40; i++) next(observation, 0, 0, true, false);

        var trace = observation.snapshot();
        assertTrue(trace.finished());
        assertNull(trace.error());
        assertEquals(101L, trace.startTick().longValue());
        assertEquals(108L, trace.contactTick().longValue());
        assertEquals(FLOOR, trace.contactY().doubleValue());
        assertEquals(0.9, trace.peakRise(), 1e-8);
        assertEquals(0.68, trace.peakUpwardVelocity(), 1e-8);
        assertEquals(28, trace.ticksAfterContact());
        assertEquals(37, trace.samples().size());
        assertFalse(trace.samples().get(8).grounded());
        assertTrue(trace.samples().get(14).grounded());
        var json = trace.evidence().getAsJsonArray("samples");
        var measured = json.get(10).getAsJsonObject();
        assertEquals(110L, measured.get("tick").getAsLong());
        assertEquals(0.68, measured.get("velocity_y").getAsDouble());
        assertEquals(FLOOR + 0.65, measured.get("feet_y").getAsDouble());
        assertFalse(measured.get("grounded").getAsBoolean());
    }

    @Test void crouchControlRecordsRawHeldKeyAndActualPoseSeparately() {
        var observation = drop(true);
        for (int i = 0; i < 27; i++) next(observation, 0, 0, true, true);
        assertFalse(observation.done());
        next(observation, 0, 0, true, true);
        var trace = observation.snapshot();
        assertTrue(trace.finished());
        assertNull(trace.error());
        assertEquals(0.0, trace.peakRise(), 1e-8);
        assertEquals(0.0, trace.peakUpwardVelocity(), 1e-8);
        var firstAirborne = trace.evidence().getAsJsonArray("samples").get(1).getAsJsonObject();
        assertTrue(firstAirborne.get("sneak_held").getAsBoolean());
        assertTrue(firstAirborne.get("sneaking").getAsBoolean());
        assertFalse(firstAirborne.get("crouching").getAsBoolean());
        assertTrue(trace.samples().getLast().grounded());
    }

    @Test void samePadPrestartJumpCannotMasqueradeAsAnAirborneStart() {
        var observation = new LandingObservation(2.5, FLOOR, 0.5, false);
        next(observation, 0, 0, true, false);
        next(observation, 3, 1, false, false);
        var trace = observation.snapshot();
        assertTrue(trace.finished());
        assertEquals("Discontinuous movement before drop", trace.error());
        assertNull(trace.startTick());
        // Both finite actual observations remain in the diagnostic prefix.
        assertEquals(2, trace.samples().size());
        assertEquals(FLOOR + 3, trace.samples().getLast().y());
    }

    @Test void rejectsLateSneakReleasedKeyWrongLaneAndTeleport() {
        var late = new LandingObservation(2.5, FLOOR, 0.5, true);
        late.sample(sample(100, 2.5, 6, 0.5, -0.1, false, false, false, false));
        assertNotNull(late.snapshot().error());

        var released = drop(true);
        released.sample(sample(109, 2.5, 0, 0.5, 0, true, false, true, true));
        assertNotNull(released.snapshot().error());

        var lane = drop(false);
        lane.sample(sample(109, 3.5, 0, 0.5, 0, true, false, false, false));
        assertNotNull(lane.snapshot().error());

        var discontinuity = drop(false);
        next(discontinuity, 3, 1, false, false);
        assertNotNull(discontinuity.snapshot().error());
    }

    @Test void missingRepeatedNonfiniteAndAbortedSamplesNeverPass() {
        for (long wrongTick : new long[]{100, 102}) {
            var observation = new LandingObservation(2.5, FLOOR, 0.5, false);
            next(observation, 6, -0.1, false, false);
            observation.sample(sample(wrongTick, 2.5, 5, 0.5, -0.1, false, false, false, false));
            assertNotNull(observation.snapshot().error());
            assertEquals(1, observation.snapshot().samples().size());
        }
        var invalid = new LandingObservation(2.5, FLOOR, 0.5, false);
        next(invalid, 6, Double.NaN, false, false);
        assertNotNull(invalid.snapshot().error());
        assertTrue(invalid.snapshot().samples().isEmpty());

        var disconnected = drop(false);
        disconnected.abort("Client player or level changed");
        next(disconnected, 0, 0, true, false);
        assertEquals("Client player or level changed", disconnected.snapshot().error());
        assertEquals(9, disconnected.snapshot().samples().size());
    }

    @Test void stationaryOrMissedFloorCannotPassAndReceiptIsBounded() {
        var stationary = new LandingObservation(2.5, FLOOR, 0.5, false);
        for (int i = 0; i < 200; i++) next(stationary, 0, 0, true, false);
        var trace = stationary.snapshot();
        assertNotNull(trace.error());
        assertNull(trace.startTick());
        assertEquals(LandingObservation.LIMIT, trace.samples().size());
        assertThrows(UnsupportedOperationException.class, () -> trace.samples().clear());
        assertTrue(Wire.GSON.toJson(trace.evidence()).getBytes(StandardCharsets.UTF_8).length < Wire.MAX_LINE);

        var missed = new LandingObservation(2.5, FLOOR, 0.5, false);
        for (double h : new double[]{3., 2., 1., 0.4, -0.1}) next(missed, h, -0.5, false, false);
        assertNotNull(missed.snapshot().error());
        assertNull(missed.snapshot().contactTick());
        assertNull(missed.snapshot().peakRise());
    }
}
