package dev.moddedmc.testkit;

import static org.junit.jupiter.api.Assertions.*;

import org.junit.jupiter.api.Test;

class PlayerTeleportObservationTest {
    private static PlayerTeleportObservation.Sample sample(long tick, double y, boolean riding) {
        return new PlayerTeleportObservation.Sample(tick, 4.5, y, 4.5, riding, "player");
    }

    @Test void requiresFirstActualResolvedReceiptAndNeverReplacesIt() {
        var observation = new PlayerTeleportObservation(10);
        assertFalse(observation.snapshot().finished());
        observation.receive(sample(10, 151.67499999701977, false));
        observation.receive(sample(11, 151.0625, true));
        var receipt = observation.snapshot();
        assertTrue(receipt.finished());
        assertNull(receipt.error());
        assertTrue(receipt.sample().matches(4.5, 151.67499999701977, 4.5, false));
        assertFalse(receipt.sample().matches(4.5, 151.0625, 4.5, false));
        assertFalse(receipt.sample().matches(4.5, 151.67499999701977, 4.5, true));
        assertEquals(10, receipt.evidence().get("received_tick").getAsLong());
    }

    @Test void rejectsExpiredInvalidAndChangedClientEvenAfterAReceipt() {
        for (var invalid : new PlayerTeleportObservation.Sample[]{
                sample(9, 151.6, false), sample(131, 151.6, false), sample(10, Double.NaN, false)}) {
            var observation = new PlayerTeleportObservation(10);
            observation.receive(invalid);
            assertNotNull(observation.snapshot().error());
            assertNull(observation.snapshot().sample());
        }
        var changed = new PlayerTeleportObservation(10);
        changed.receive(sample(11, 151.6, false));
        changed.invalidate("Client player, level or connection changed");
        assertNotNull(changed.snapshot().error());
        assertNotNull(changed.snapshot().sample());
        var expired = new PlayerTeleportObservation(10);
        expired.expire(131);
        assertNotNull(expired.snapshot().error());
    }
}
