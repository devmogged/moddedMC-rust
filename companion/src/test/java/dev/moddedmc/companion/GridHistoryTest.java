package dev.moddedmc.companion;

import net.minecraft.network.chat.contents.TranslatableContents;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class GridHistoryTest {
    @Test
    void totalsAndElapsedUseTheReleasedUnitsAndPluralThresholds() {
        var total = GridHistory.total(123456789);
        assertEquals("123,456,789 total", total.getString());
        assertEquals("misc.refinedstorage.total",
                assertInstanceOf(TranslatableContents.class, total.getContents()).getKey());
        assertEquals(0xaaaaaa, total.getStyle().getColor().getValue());
        long time = 1_000_000_000L;
        assertEquals("Last modified just now by TestClient", GridHistory.elapsed(time, time + 10_999, "TestClient").getString());
        assertEquals("Last modified 11 seconds ago by TestClient", GridHistory.elapsed(time, time + 11_000, "TestClient").getString());
        assertEquals("Last modified 1 minute ago by TestClient", GridHistory.elapsed(time, time + 60_000, "TestClient").getString());
        assertEquals("Last modified 1 hour ago by TestClient", GridHistory.elapsed(time, time + 3_600_000, "TestClient").getString());
        assertEquals("Last modified 1 day ago by TestClient", GridHistory.elapsed(time, time + 86_400_000, "TestClient").getString());
        assertEquals("Last modified 1 week ago by TestClient", GridHistory.elapsed(time, time + 604_800_000, "TestClient").getString());
        assertEquals("Last modified 1 year ago by TestClient", GridHistory.elapsed(time, time + 31_536_000_000L, "TestClient").getString());
        assertEquals("Last modified just now by TestClient", GridHistory.elapsed(time, time - 1, "TestClient").getString());
    }

    @Test
    void localQueriesSkipOnlyBlankAndConsecutiveDuplicatesAndClampInBothDirections() {
        var queries = new GridHistory.LocalQueries();
        assertEquals("", queries.older());
        assertEquals("", queries.newer());
        queries.save("  ");
        queries.save("diamond");
        queries.save("diamond");
        queries.save("gold");
        assertEquals("gold", queries.older());
        assertEquals("diamond", queries.older());
        assertEquals("diamond", queries.older());
        assertEquals("gold", queries.newer());
        assertEquals("", queries.newer());
        assertEquals("", queries.newer());
        queries.save("diamond");
        assertEquals("diamond", queries.older());
        assertEquals("gold", queries.older());
        assertEquals("", new GridHistory.LocalQueries().older());
    }
}
