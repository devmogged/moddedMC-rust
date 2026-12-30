package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.IOException;
import org.junit.jupiter.api.Test;

class MiningReservationTest {
    @Test void onlyTheIssuedLogicalWireGetsTheDeclaredMaterial() throws IOException {
        int wire = 915;
        assertEquals(MiningReservation.BREWING_STAND,
                MiningReservation.select(wire, false, false, true, false, true, null, null, 915));
        assertEquals(MiningReservation.NONE,
                MiningReservation.select(wire, false, false, true, false, true, null, null, null));
        assertEquals(MiningReservation.CHEST,
                MiningReservation.select(wire, true, false, true, false, true, null, null, null));
        assertEquals(MiningReservation.WOOD,
                MiningReservation.select(wire, false, false, false, false, false, 915, null, null));
        assertEquals(MiningReservation.DISPENSER,
                MiningReservation.select(wire, false, false, false, false, false, null, 915, null));
    }

    @Test void woolNeedsAnExclusiveTripwireReservation() throws IOException {
        assertEquals(MiningReservation.WOOL,
                MiningReservation.select(915, false, true, true, false, true, null, null, null));
        assertThrows(IOException.class, () ->
                MiningReservation.select(915, false, true, false, false, false, null, null, null));
        assertThrows(IOException.class, () ->
                MiningReservation.select(915, true, true, true, false, true, null, null, null));
        assertThrows(IOException.class, () ->
                MiningReservation.select(915, false, true, true, false, true, null, null, 915));
    }

    @Test void reviewedEmptyHandRatesRequireExactWireAndNoOverlappingMaterial() throws IOException {
        for (float hardness : new float[]{0.35F, 0.5F, 2.0F, 5.0F})
            MiningReservation.validateEmptyHand(915, 915, hardness, false);
        for (float hardness : new float[]{0.0F, -1.0F, 0.4F, Float.NaN, Float.POSITIVE_INFINITY})
            assertThrows(IOException.class, () ->
                    MiningReservation.validateEmptyHand(915, 915, hardness, false));
        assertThrows(IOException.class, () -> MiningReservation.validateEmptyHand(915, 916, 0.5F, false));
        assertThrows(IOException.class, () -> MiningReservation.validateEmptyHand(-1, -1, 0.5F, false));
        assertThrows(IOException.class, () -> MiningReservation.validateEmptyHand(915, 915, 0.5F, true));
        assertEquals(1.0F / 15.0F, MiningReservation.emptyHandProgress(1.0F, 0.5F), 0.000001F);
        assertEquals(1.0F / 150.0F, MiningReservation.emptyHandProgress(1.0F, 5.0F), 0.000001F);
        assertEquals(1.0F / 60.0F, MiningReservation.emptyHandProgress(1.0F, 2.0F), 0.000001F);
        assertEquals(1.0F / 10.5F, MiningReservation.emptyHandProgress(1.0F, 0.35F), 0.000001F);
        assertEquals(0.0F, MiningReservation.emptyHandProgress(0.0F, 0.5F));
    }

    @Test void rejectsMismatchedAndOverlappingDonors() {
        assertThrows(IOException.class, () -> MiningReservation.select(915, false, false, true, false, true, null, null, 916));
        assertThrows(IOException.class, () -> MiningReservation.select(915, false, false, true, false, false, null, null, 915));
        assertThrows(IOException.class, () -> MiningReservation.select(915, true, false, true, false, true, null, null, 915));
        assertThrows(IOException.class, () -> MiningReservation.select(915, false, false, false, false, true, 915, null, 915));
        assertThrows(IOException.class, () -> MiningReservation.select(915, false, false, false, false, true, null, 915, 915));
        assertThrows(IOException.class, () -> MiningReservation.select(915, false, false, false, false, false, 915, 915, null));
        assertThrows(IOException.class, () -> MiningReservation.select(915, false, false, false, true, false, null, 915, null));
        assertThrows(IOException.class, () -> MiningReservation.select(915, true, false, false, false, false, null, null, null));
    }
}
