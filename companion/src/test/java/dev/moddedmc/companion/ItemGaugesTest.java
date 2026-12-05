package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import java.io.IOException;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

class ItemGaugesTest {
    private static final String JSON = """
            {"example:charge":{"data_key":"energy","capacity":5000,"bar_color":49151,
            "text_color":5636095,"unit":"⚡"}}
            """;

    @Test
    void gaugeUsesConfiguredCapacityAndReleasedRounding() throws IOException {
        var gauge = ItemGauges.parse(JSON).get(Identifier.parse("example:charge"));
        assertNotNull(gauge);
        assertEquals(0, gauge.width(0));
        assertEquals(4, gauge.width(1500));
        assertEquals(13, gauge.width(5000));
        assertEquals(13, gauge.width(Integer.MAX_VALUE));
        assertEquals(0x00bfff, gauge.barColor());
        var configured = ItemGauges.parse(JSON.replace("5000", "1800")).get(Identifier.parse("example:charge"));
        assertEquals(11, configured.width(1500));
        assertEquals("999", ItemGauges.format(999));
        assertEquals("1.0K", ItemGauges.format(1000));
        assertEquals("1.3K", ItemGauges.format(1250));
        assertEquals("1.0M", ItemGauges.format(1_000_000));
        assertEquals("1.0G", ItemGauges.format(1_000_000_000));
    }

    @Test
    void rejectsInvalidCapacityColorKeyAndVanillaOverride() {
        assertThrows(IOException.class, () -> ItemGauges.parse(JSON.replace("5000", "0")));
        assertThrows(IOException.class, () -> ItemGauges.parse(JSON.replace("49151", "16777216")));
        assertThrows(IOException.class, () -> ItemGauges.parse(JSON.replace("energy", "bad key")));
        assertThrows(IOException.class, () -> ItemGauges.parse(JSON.replace("example:charge", "minecraft:paper")));
    }
}
