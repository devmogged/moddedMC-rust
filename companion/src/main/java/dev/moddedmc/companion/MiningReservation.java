package dev.moddedmc.companion;

import java.io.IOException;

/** Only the material bound to this logical state and issued wire may override vanilla mining. */
enum MiningReservation {
    NONE, CHEST, WOOL, WOOD, DISPENSER, BREWING_STAND;

    static MiningReservation select(int wire, boolean chest, boolean wool, boolean chestCarrier,
                                    boolean dispenserCarrier, boolean tripwireCarrier,
                                    Integer wood, Integer dispenser, Integer brewing)
            throws IOException {
        int count = (chest ? 1 : 0) + (wool ? 1 : 0) + (wood != null ? 1 : 0)
                + (dispenser != null ? 1 : 0) + (brewing != null ? 1 : 0);
        if (count > 1 || (chest && !chestCarrier) || (wool && !tripwireCarrier)
                || (wood != null && wood != wire)
                || (dispenser != null && (dispenser != wire || dispenserCarrier))
                || (brewing != null && (brewing != wire || !tripwireCarrier))) {
            throw new IOException("Mismatched logical mining reservation");
        }
        if (chest) return CHEST;
        if (wool) return WOOL;
        if (wood != null) return WOOD;
        if (dispenser != null) return DISPENSER;
        if (brewing != null) return BREWING_STAND;
        return NONE;
    }

    static void validateEmptyHand(int issuedWire, int actualWire, float hardness, boolean overlap)
            throws IOException {
        if (issuedWire < 0 || issuedWire != actualWire || overlap
                || (hardness != 0.35F && hardness != 0.5F && hardness != 2.0F && hardness != 5.0F))
            throw new IOException("Invalid reviewed empty-hand mining reservation");
    }

    static float emptyHandProgress(float speed, float hardness) {
        return speed / hardness / 30.0F;
    }
}
