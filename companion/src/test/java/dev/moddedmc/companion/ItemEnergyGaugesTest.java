package dev.moddedmc.companion;

import java.io.IOException;
import java.util.OptionalLong;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.contents.TranslatableContents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class ItemEnergyGaugesTest {
    private static final String KEY = "test:charge";
    private static final long CAPACITY = 9_000_000_000L;

    @Test
    void longSamplesAndBarBoundariesPreserveLegacyGaugeBehavior() {
        var gauge = new ItemEnergyGauges.Gauge(KEY, CAPACITY, "");
        var tag = new CompoundTag();
        assertEquals(OptionalLong.of(0L), gauge.amount(tag));
        assertEquals(0, gauge.width(0L));
        assertEquals(0xff0000, gauge.color(0L));
        tag.putLong(KEY, 4_500_000_000L);
        assertEquals(OptionalLong.of(4_500_000_000L), gauge.amount(tag));
        var original = tag.copy();
        assertEquals(7, gauge.width(4_500_000_000L));
        assertEquals(0xffff00, gauge.color(4_500_000_000L));
        assertEquals(50, gauge.percentage(4_500_000_000L));
        assertEquals(13, gauge.width(CAPACITY));
        assertEquals(0x00ff00, gauge.color(CAPACITY));
        assertEquals(100, gauge.percentage(CAPACITY));
        assertEquals(original, tag);
        assertEquals(OptionalLong.empty(), gauge.amount(wrongType()));
        tag.putLong(KEY, -1L);
        assertEquals(OptionalLong.of(0L), gauge.amount(tag));
        tag.putLong(KEY, Long.MAX_VALUE);
        assertEquals(OptionalLong.of(CAPACITY), gauge.amount(tag));
        assertEquals(33, gauge.percentage(2_999_999_999L));

        var legacy = new ItemGauges.Gauge("test:legacy", 100, 0x123456, 0xffffff, "FE", null);
        assertEquals(0, legacy.width(0));
        assertEquals(7, legacy.width(50));
        assertEquals(0x123456, legacy.color(0));
        assertEquals(0x123456, legacy.color(100));
        assertEquals("50FE / 100FE", legacy.tooltip(50).getString());
    }

    private static CompoundTag wrongType() {
        var tag = new CompoundTag();
        tag.putInt(KEY, 12);
        return tag;
    }

    @Test
    void fullLongCapacityAndNumericTooltipUseGroupedValuesAndTruncation() {
        var gauge = new ItemEnergyGauges.Gauge(KEY, Long.MAX_VALUE, "");
        assertEquals(13, gauge.width(Long.MAX_VALUE));
        assertEquals(0x00ff00, gauge.color(Long.MAX_VALUE));
        assertEquals(100, gauge.percentage(Long.MAX_VALUE));
        // Preserve the source release’s floating-point percentage and width rounding
        // at the representability limit; the stored amount itself remains exact.
        assertEquals(100, gauge.percentage(Long.MAX_VALUE - 1));
        assertEquals(13, gauge.width(Long.MAX_VALUE - 1));
        assertEquals("9,223,372,036,854,775,806", ItemEnergyGauges.format(Long.MAX_VALUE - 1));
        assertEquals("∞", ItemEnergyGauges.format(Long.MAX_VALUE));
        assertEquals("4,500,000,000", ItemEnergyGauges.format(4_500_000_000L));
        var ordinary = new ItemEnergyGauges.Gauge(KEY, CAPACITY, "");
        var tooltip = ordinary.tooltip(2_999_999_999L);
        assertEquals("Stored: 2,999,999,999 / 9,000,000,000 (33%)", tooltip.getString());
        assertEquals(0xaaaaaa, tooltip.getStyle().getColor().getValue());
        var translated = assertInstanceOf(TranslatableContents.class, tooltip.getContents());
        for (int i = 0; i < 2; i++) {
            var value = assertInstanceOf(Component.class, translated.getArgs()[i]);
            assertEquals(0xffffff, value.getStyle().getColor().getValue());
        }
        assertEquals("Stored: ∞ / ∞ (100%)", gauge.tooltip(Long.MAX_VALUE).getString());
    }

    @Test
    void isolatedMetadataRequiresAnExactPositiveLongAndNoVanillaOverride() throws IOException {
        String json = """
            {"test:meter":{"data_key":"test:charge","capacity":9223372036854775807,"tooltip_key":""}}
            """;
        var map = ItemEnergyGauges.parse(json);
        assertEquals(Long.MAX_VALUE, map.get(Identifier.fromNamespaceAndPath("test", "meter")).capacity());
        assertFalse(map.containsKey(Identifier.fromNamespaceAndPath("test", "disabled")));
        assertTrue(ItemEnergyGauges.parse("{}").isEmpty());
        for (String invalid : new String[] {"0", "-1", "3.5", "9223372036854775808", "\"5\""}) {
            assertThrows(IOException.class, () -> ItemEnergyGauges.parse(
                    "{\"test:meter\":{\"data_key\":\"test:charge\",\"capacity\":" + invalid + "}}"));
        }
        assertThrows(IOException.class, () -> ItemEnergyGauges.parse(json.replace("test:meter", "minecraft:paper")));
        assertThrows(IOException.class, () -> ItemEnergyGauges.parse(json.replace("test:charge", "bad key")));
    }
}
