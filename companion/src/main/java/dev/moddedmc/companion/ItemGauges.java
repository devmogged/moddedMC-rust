package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.ChatFormatting;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;
import org.slf4j.LoggerFactory;

/** Presentation of an opt-in synchronized custom-data integer; never changes a stack. */
public final class ItemGauges {
    private static final String ENTRY = "assets/moddedmc/moddedmc/item_gauges.json";
    private static final int MAX_BYTES = 1_048_576;

    private ItemGauges() {}

    public record Wear(String prefix, int offset) {
        int amount(byte[] data) {
            if (offset + 2 > data.length) return 0;
            for (int i = 0; i < prefix.length(); i++) {
                if (data[i] != prefix.charAt(i)) return 0;
            }
            return Byte.toUnsignedInt(data[offset]) | (Byte.toUnsignedInt(data[offset + 1]) << 8);
        }
    }

    public record Gauge(String dataKey, int capacity, int barColor, int textColor, String unit, Wear wear) {
        public int amount(ItemStack stack) {
            var tag = stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY).copyTag();
            return wear == null ? Math.max(0, tag.getIntOr(dataKey, 0))
                    : tag.getByteArray(dataKey).map(wear::amount).orElse(0);
        }

        public int width(int amount) {
            float fraction = Math.clamp((float) amount / capacity, 0f, 1f);
            return Math.round((wear == null ? fraction : 1f - fraction) * 13f);
        }

        public int color(int amount) {
            if (wear == null) return barColor;
            float remaining = 1f - Math.clamp((float) amount / capacity, 0f, 1f);
            return Mth.hsvToRgb(remaining / 3f, 1f, 1f);
        }

        public Component tooltip(int amount) {
            return Component.literal(format(amount) + unit).withStyle(style -> style.withColor(textColor))
                    .append(Component.literal(" / ").withStyle(ChatFormatting.GRAY))
                    .append(Component.literal(format(capacity) + unit).withStyle(style -> style.withColor(textColor)));
        }
    }

    static String format(int amount) {
        if (amount >= 1_000_000_000) return Math.round(amount / 100_000_000d) / 10d + "G";
        if (amount >= 1_000_000) return Math.round(amount / 100_000d) / 10d + "M";
        if (amount >= 1_000) return Math.round(amount / 100d) / 10d + "K";
        return Integer.toString(amount);
    }

    static Map<Identifier, Gauge> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException invalid) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read item gauges", invalid);
            return Map.of();
        }
    }

    static Map<Identifier, Gauge> load(ZipFile zip) {
        try {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Item gauge catalog too large");
                return parse(new String(bytes, StandardCharsets.UTF_8));
            }
        } catch (IOException | RuntimeException invalid) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read item gauges", invalid);
            return Map.of();
        }
    }

    static Map<Identifier, Gauge> parse(String json) throws IOException {
        var result = new HashMap<Identifier, Gauge>();
        for (var entry : JsonParser.parseString(json).getAsJsonObject().entrySet()) {
            var id = Identifier.tryParse(entry.getKey());
            var definition = entry.getValue().getAsJsonObject();
            String key = definition.get("data_key").getAsString();
            int capacity = definition.get("capacity").getAsBigDecimal().intValueExact();
            int barColor = definition.get("bar_color").getAsBigDecimal().intValueExact();
            int textColor = definition.get("text_color").getAsBigDecimal().intValueExact();
            String unit = definition.get("unit").getAsString();
            if (id == null || id.getNamespace().equals("minecraft") || !key.matches("[a-zA-Z0-9_.:-]{1,128}")
                    || capacity <= 0 || barColor < 0 || barColor > 0xffffff || textColor < 0 || textColor > 0xffffff
                    || unit.getBytes(StandardCharsets.UTF_8).length > 16 || unit.codePoints().anyMatch(Character::isISOControl)) {
                throw new IOException("Invalid item gauge declaration");
            }
            Wear wear = null;
            if (definition.has("wear")) {
                var layout = definition.getAsJsonObject("wear");
                String prefix = layout.get("prefix").getAsString();
                int offset = layout.get("offset").getAsBigDecimal().intValueExact();
                if (!prefix.matches("[a-zA-Z0-9]{1,32}") || offset < prefix.length() || offset > 1022) {
                    throw new IOException("Invalid item wear layout");
                }
                wear = new Wear(prefix, offset);
            }
            result.put(id, new Gauge(key, capacity, barColor, textColor, unit, wear));
        }
        return Map.copyOf(result);
    }
}
