package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.HexFormat;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.RegistryOps;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;

/** Bounded, visual-only rows for a pack-defined standalone screen. */
final class StandaloneItemGrid {
    static final int CELL = 18;
    static final int SCROLL_WIDTH = 9;
    static final int MAX_ROWS = 512;
    private static final int MAX_STACK_HEX = 32_768;
    private static final int MAX_STACK_HEAP = 65_536;

    private StandaloneItemGrid() {}

    record Row(Identifier item, Identifier carrier, Identifier model, String action,
               long count, String label, String category, CompoundTag original) {
        CompoundTag displayTag() {
            var tag = original.copy();
            tag.putString("id", carrier.toString());
            // The stock/order amount is a separate server field, never an inventory stack.
            tag.putInt("count", 1);
            return tag;
        }

        ItemStack display(Level level) {
            if (level == null) return ItemStack.EMPTY;
            var tag = displayTag();
            try {
                var ops = RegistryOps.create(NbtOps.INSTANCE, level.registryAccess());
                var stack = ItemStack.CODEC.parse(ops, tag).result().orElse(ItemStack.EMPTY);
                if (stack.isEmpty()) return ItemStack.EMPTY;
                if (model != null) {
                    var components = original.getCompound("components").orElseThrow();
                    boolean explicit = components.contains("minecraft:item_model")
                            || components.contains("!minecraft:item_model");
                    if (explicit && !model.equals(stack.get(DataComponents.ITEM_MODEL))) {
                        return ItemStack.EMPTY;
                    }
                    if (!explicit) stack.set(DataComponents.ITEM_MODEL, model);
                }
                return stack;
            } catch (RuntimeException ignored) {
                return ItemStack.EMPTY;
            }
        }
    }

    // Null means a malformed grid; an omitted source is a legitimate empty view.
    static List<Row> parse(JsonElement source) {
        if (source == null) return List.of();
        if (!source.isJsonArray() || source.getAsJsonArray().size() > MAX_ROWS) return null;
        var rows = new ArrayList<Row>();
        var actions = new HashSet<String>();
        try {
            for (var value : source.getAsJsonArray()) {
                if (!value.isJsonObject()) return null;
                var row = parseRow(value.getAsJsonObject());
                if (row == null || row.action != null && !actions.add(row.action)) return null;
                rows.add(row);
            }
        } catch (IOException | RuntimeException ignored) {
            return null;
        }
        return List.copyOf(rows);
    }

    // Older servers omit this field; they cannot authorize a grid action.
    static Set<String> authorizedActions(JsonElement source) {
        if (source == null) return Set.of();
        if (!source.isJsonArray() || source.getAsJsonArray().size() > MAX_ROWS) return null;
        var actions = new HashSet<String>();
        for (var value : source.getAsJsonArray()) {
            if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString()
                    || identifier(value.getAsString()) == null || !actions.add(value.getAsString())) return null;
        }
        return Set.copyOf(actions);
    }

    static boolean admitAction(Row row, Set<String> authorized, Set<String> seen) {
        return row.action == null || (authorized != null && authorized.contains(row.action) && seen.add(row.action));
    }

    private static Row parseRow(JsonObject row) throws IOException {
        String itemText = text(row, "item", 160, false);
        String carrierText = text(row, "carrier", 160, true);
        String modelText = text(row, "model", 160, true);
        String action = text(row, "action", 160, true);
        String label = text(row, "label", 128, true);
        String category = text(row, "category", 128, true);
        var item = identifier(itemText);
        var carrier = carrierText == null && item != null ? item : identifier(carrierText);
        var model = identifier(modelText);
        if (item == null || carrier == null || !carrier.getNamespace().equals("minecraft")
                || item.getNamespace().equals("minecraft") && !item.equals(carrier)
                || !item.getNamespace().equals("minecraft") && (carrierText == null || model == null)
                || modelText != null && model == null || action != null && identifier(action) == null) return null;
        var amount = row.get("count");
        if (amount == null || !amount.isJsonPrimitive()) return null;
        String decimal = amount.getAsString();
        if (!decimal.matches("0|[1-9][0-9]{0,18}")) return null;
        long count = Long.parseLong(decimal);
        String encoded = text(row, "stack", MAX_STACK_HEX, false);
        if (encoded == null || encoded.isEmpty() || (encoded.length() & 1) != 0
                || !encoded.matches("[0-9a-f]+")) return null;
        try (var input = new DataInputStream(new ByteArrayInputStream(HexFormat.of().parseHex(encoded)))) {
            var tag = NbtIo.read(input, NbtAccounter.create(MAX_STACK_HEAP));
            if (input.read() != -1 || !itemText.equals(tag.getStringOr("id", ""))
                    || tag.getIntOr("count", 0) < 1 || tag.getIntOr("count", 0) > 255
                    || tag.getCompound("components").isEmpty()) return null;
            return new Row(item, carrier, model, action, count,
                    label == null ? "" : label, category == null ? "" : category, tag);
        }
    }

    private static String text(JsonObject row, String field, int limit, boolean optional) {
        var value = row.get(field);
        if (value == null && optional) return null;
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString()) {
            throw new IllegalArgumentException("Invalid item grid field");
        }
        String text = value.getAsString();
        if (text.length() > limit || text.codePoints().anyMatch(Character::isISOControl)) {
            throw new IllegalArgumentException("Oversized item grid field");
        }
        return text;
    }

    private static Identifier identifier(String value) {
        if (value == null || value.length() > 160
                || !value.matches("[a-z0-9_.-]+:[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*")) return null;
        for (String part : value.substring(value.indexOf(':') + 1).split("/")) {
            if (part.equals(".") || part.equals("..")) return null;
        }
        return Identifier.tryParse(value);
    }

    static boolean matches(Row row, String displayedName, String query) {
        String source = (row.item + " " + row.label + " " + row.category + " " + displayedName)
                .toLowerCase(Locale.ROOT);
        for (String term : query.strip().toLowerCase(Locale.ROOT).split("\\s+")) {
            if (!source.contains(term)) return false;
        }
        return true;
    }

    static int maxOffset(int count, int columns, int rows) {
        return Math.max(0, (count + columns - 1) / columns - rows);
    }

    static int indexAt(double x, double y, int columns, int rows, int offset) {
        if (!Double.isFinite(x) || !Double.isFinite(y) || x < 0 || y < 0
                || x >= columns * CELL || y >= rows * CELL) return -1;
        return (offset + (int) y / CELL) * columns + (int) x / CELL;
    }

    static String clickGesture(int button, boolean shift) {
        return switch (button) {
            case 0 -> shift ? "click-shift-left" : "click-left";
            case 1 -> shift ? "click-shift-right" : "click-right";
            default -> null;
        };
    }

    static String wheelGesture(double vertical, boolean shift) {
        if (!Double.isFinite(vertical) || vertical == 0) return null;
        return vertical > 0 ? (shift ? "wheel-shift-up" : "wheel-up")
                : (shift ? "wheel-shift-down" : "wheel-down");
    }
}
