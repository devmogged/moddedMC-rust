package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.text.NumberFormat;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.OptionalLong;
import java.util.zip.ZipFile;
import net.minecraft.ChatFormatting;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.LongTag;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;
import org.slf4j.LoggerFactory;

/** A separate opt-in long gauge catalog; it cannot mutate a stack or its energy. */
public final class ItemEnergyGauges {
    private static final String ENTRY = "assets/moddedmc/moddedmc/item_energy_gauges.json";
    private static final int MAX_BYTES = 1_048_576;
    private static final String FALLBACK = "Stored: %s / %s (%s%%)";

    private ItemEnergyGauges() {}

    public record Gauge(String dataKey, long capacity, String tooltipKey) {
        public Gauge {
            if (!validKey(dataKey, false) || capacity <= 0 || !validKey(tooltipKey, true)) {
                throw new IllegalArgumentException("Invalid item energy gauge");
            }
        }

        public OptionalLong amount(ItemStack stack) {
            var custom = stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY);
            return amount(custom.copyTag());
        }

        OptionalLong amount(CompoundTag tag) {
            if (!tag.contains(dataKey)) return OptionalLong.of(0L);
            // Existing native batteries use a long. Do not silently truncate, widen a wrong
            // NBT type, or show a malformed value as empty energy.
            if (!(tag.get(dataKey) instanceof LongTag)) return OptionalLong.empty();
            return OptionalLong.of(bounded(tag.getLongOr(dataKey, 0L)));
        }

        private long bounded(long amount) {
            return Math.clamp(amount, 0L, capacity);
        }

        public int width(long amount) {
            return (int) Math.round(13D * (bounded(amount) / (double) capacity));
        }

        public int color(long amount) {
            float fraction = (float) bounded(amount) / (float) capacity;
            return Mth.hsvToRgb(fraction / 3F, 1F, 1F);
        }

        int percentage(long amount) {
            return (int) (100D * (bounded(amount) / (double) capacity));
        }

        public Component tooltip(long amount) {
            var stored = Component.literal(format(bounded(amount))).withStyle(ChatFormatting.WHITE);
            var maximum = Component.literal(format(capacity)).withStyle(ChatFormatting.WHITE);
            String key = tooltipKey.isEmpty() ? "moddedmc.item_energy.stored" : tooltipKey;
            return Component.translatableWithFallback(key, FALLBACK, stored, maximum,
                    Component.literal(Integer.toString(percentage(amount)))).withStyle(ChatFormatting.GRAY);
        }
    }

    static String format(long amount) {
        return amount == Long.MAX_VALUE ? "∞" : NumberFormat.getIntegerInstance(Locale.US).format(amount);
    }

    private static boolean validKey(String key, boolean permitsEmpty) {
        return key != null && ((permitsEmpty && key.isEmpty()) || key.matches("[a-zA-Z0-9_.:-]{1,128}"));
    }

    static Map<Identifier, Gauge> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Item energy gauge catalog too large");
                return parse(new String(bytes, StandardCharsets.UTF_8));
            }
        } catch (IOException | RuntimeException invalid) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read item energy gauges", invalid);
            return Map.of();
        }
    }

    static Map<Identifier, Gauge> parse(String json) throws IOException {
        var root = JsonParser.parseString(json).getAsJsonObject();
        var result = new HashMap<Identifier, Gauge>();
        for (var entry : root.entrySet()) {
            var id = Identifier.tryParse(entry.getKey());
            var definition = entry.getValue().getAsJsonObject();
            if (id == null || id.getNamespace().equals("minecraft") || !definition.has("capacity")
                    || !definition.get("capacity").isJsonPrimitive()
                    || !definition.getAsJsonPrimitive("capacity").isNumber()
                    || !definition.has("data_key") || !definition.get("data_key").isJsonPrimitive()
                    || !definition.getAsJsonPrimitive("data_key").isString()
                    || (definition.has("tooltip_key") && (!definition.get("tooltip_key").isJsonPrimitive()
                    || !definition.getAsJsonPrimitive("tooltip_key").isString()))) {
                throw new IOException("Invalid item energy gauge declaration");
            }
            try {
                var gauge = new Gauge(definition.get("data_key").getAsString(),
                        definition.get("capacity").getAsBigDecimal().longValueExact(),
                        definition.has("tooltip_key") ? definition.get("tooltip_key").getAsString() : "");
                result.put(id, gauge);
            } catch (RuntimeException invalid) {
                throw new IOException("Invalid item energy gauge fields", invalid);
            }
        }
        return Map.copyOf(result);
    }
}
