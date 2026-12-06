package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

class NamedStatisticsTest {
    @Test
    void decodesNamedCountsInResourceOrder() {
        var counts = NamedStatistics.decode(packet("{\"z:second\":0,\"a:first\":2147483647}"));
        assertEquals(Map.of("a:first", Integer.MAX_VALUE, "z:second", 0), counts);
        assertEquals(List.of("a:first", "z:second"), List.copyOf(counts.keySet()));
    }

    @Test
    void rejectsInvalidSnapshots() {
        assertTrue(NamedStatistics.decode(new byte[]{2, '{', '}'}).isEmpty());
        assertTrue(NamedStatistics.decode(packet("{\"lootr:test\":-1}")).isEmpty());
        assertTrue(NamedStatistics.decode(packet("{\"lootr:test\":1.5}")).isEmpty());
        assertTrue(NamedStatistics.decode(packet("{\"lootr:test\":\"5\"}")).isEmpty());
    }

    private static byte[] packet(String json) {
        return ("\u0001" + json).getBytes(StandardCharsets.UTF_8);
    }
}
