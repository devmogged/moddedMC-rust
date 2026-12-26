package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.util.Set;
import org.junit.jupiter.api.Test;

class OpaqueLeafCarriersTest {
    @Test
    void onlyDryReservedDistanceVariantsAreEligible() {
        for (int distance = 1; distance <= 6; distance++) {
            assertTrue(OpaqueLeafCarriers.reservedDryLeaf(true, distance, false));
            assertFalse(OpaqueLeafCarriers.reservedDryLeaf(true, distance, true));
            assertFalse(OpaqueLeafCarriers.reservedDryLeaf(false, distance, false));
        }
        assertFalse(OpaqueLeafCarriers.reservedDryLeaf(true, 7, false));
        assertFalse(OpaqueLeafCarriers.reservedDryLeaf(true, 0, false));
    }

    @Test
    void missingCatalogIsCompatibleAndCompleteValidatedSetsAreAccepted() throws IOException {
        assertEquals(Set.of(), OpaqueLeafCarriers.parse(null, id -> false));
        assertEquals(Set.of(), OpaqueLeafCarriers.parse(JsonParser.parseString("[]"), id -> false));
        assertEquals(Set.of(11, 12), OpaqueLeafCarriers.parse(JsonParser.parseString("[12,11]"),
                id -> id == 11 || id == 12));
    }

    @Test
    void anyUnknownReservedIdDuplicateOrMalformedEntryRejectsTheWholeHint() {
        for (String invalid : new String[]{"[11,7]", "[11,11]", "[11,-1]", "[11,65536]", "[11,11.5]",
                "[11,2147483648]", "[11,\"12\"]", "[11,null]", "[11,true]", "{}", "null"}) {
            assertThrows(IOException.class, () -> OpaqueLeafCarriers.parse(JsonParser.parseString(invalid),
                    id -> id == 11 || id == 12), invalid);
        }
        var oversized = new JsonArray();
        for (int id = 0; id <= 8192; id++) oversized.add(id);
        assertThrows(IOException.class, () -> OpaqueLeafCarriers.parse(oversized, id -> true));
    }
}
