package dev.moddedmc.companion;

import java.text.NumberFormat;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.IntTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.LongTag;
import net.minecraft.nbt.NbtOps;
import net.minecraft.nbt.StringTag;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.RegistryOps;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;

/** Optional visual-only detailed rows for an explicitly marked ordinary local Grid. */
public final class GridHistory {
    private static final String KEY = "refinedstorage:grid_history";
    private static final String TRANSLATION = "misc.refinedstorage.";
    private static final int SORT_SLOT = 51;
    private static final int ROWS = 45;

    private GridHistory() {}

    private record Entry(ItemStack witness, long total, long time, String actor) {}
    private record Frame(ChestMenu menu, Entry[] rows) {}

    // Owned by one actual SearchScreen, never a global item or client cache.
    // Native data components are immutable and replaced on a new slot image.
    static final class Cache {
        private CustomData last;
        private Frame parsed;

        private Frame read(Minecraft client, ChestMenu menu, CustomData data) {
            if (last != data) {
                last = data;
                parsed = parse(client, menu, data);
            }
            return parsed;
        }
    }

    private static Frame frame(Minecraft client) {
        if (!Companion.negotiated() || client.player == null || client.level == null
                || !(client.gui.screen() instanceof SearchScreen screen)) return null;
        var menu = screen.getMenu();
        if (menu != client.player.containerMenu || menu.containerId != screen.open.menu()
                || menu.getRowCount() != 6) return null;
        var button = menu.getSlot(SORT_SLOT).getItem();
        if (!button.is(Items.HOPPER) && !button.is(Items.NAME_TAG)
                && !button.is(Items.COMPARATOR) && !button.is(Items.CLOCK)) return null;
        return screen.gridHistory.read(client, menu, button.get(DataComponents.CUSTOM_DATA));
    }

    private static Frame parse(Minecraft client, ChestMenu menu, CustomData data) {
        if (data == null) return null;
        var spec = data.copyTag().getCompoundOrEmpty("moddedmc:screen_state").getCompound(KEY).orElse(null);
        if (spec == null || spec.sizeInBytes() > 64 * 1024
                || !(spec.get("version") instanceof IntTag) || spec.getIntOr("version", 0) != 1
                || !(spec.get("rows") instanceof ListTag rows) || rows.size() > ROWS) return null;
        long seen = 0;
        var entries = new Entry[ROWS];
        var ops = RegistryOps.create(NbtOps.INSTANCE, client.level.registryAccess());
        for (int i = 0; i < rows.size(); i++) {
            var row = rows.getCompound(i).orElse(null);
            if (row == null || !(row.get("slot") instanceof IntTag)
                    || !(row.get("total") instanceof LongTag)
                    || !(row.get("stack") instanceof CompoundTag witness) || witness.sizeInBytes() > 16 * 1024
                    || !witness.getStringOr("id", "").startsWith("minecraft:")) return null;
            int slot = row.getIntOr("slot", -1);
            long total = row.getLongOr("total", 0);
            if (slot < 0 || slot >= ROWS || total <= 0 || (seen & (1L << slot)) != 0) return null;
            seen |= 1L << slot;
            boolean hasActor = row.contains("actor");
            if (hasActor != row.contains("time")) return null;
            if (hasActor && (!(row.get("actor") instanceof StringTag) || !(row.get("time") instanceof LongTag)
                    || row.getLongOr("time", 0) <= 0 || !actorValid(row.getStringOr("actor", "")))) return null;
            try {
                var expected = ItemStack.CODEC.parse(ops, witness).result().orElse(ItemStack.EMPTY);
                if (expected.isEmpty() || expected.getCount() != Math.min(total, 64)) continue;
                entries[slot] = new Entry(expected, total,
                        hasActor ? row.getLongOr("time", 0) : 0,
                        hasActor ? row.getStringOr("actor", "") : null);
            } catch (RuntimeException malformed) {
                // This row is not a proven exact client ItemStack witness.
            }
        }
        return new Frame(menu, entries);
    }

    static boolean active() {
        return Companion.negotiated() && frame(Minecraft.getInstance()) != null;
    }

    private static boolean actorValid(String actor) {
        return !actor.isEmpty() && actor.length() <= 256 && actor.chars().noneMatch(Character::isISOControl);
    }

    /**
     * Called by the same ordinary stack tooltip path used by the actual client
     * renderer. The item's identity and count must still be the exact live row;
     * neither the physical player's inventory nor a different screen is eligible.
     */
    public static List<Component> append(ItemStack stack, List<Component> original) {
        if (!Companion.negotiated() || stack.isEmpty() || original.isEmpty()) return null;
        var client = Minecraft.getInstance();
        var frame = frame(client);
        if (frame == null) return null;
        int index = -1;
        for (int i = 0; i < frame.menu.slots.size(); i++) {
            if (frame.menu.getSlot(i).getItem() != stack) continue;
            if (i >= ROWS || index >= 0) return null;
            index = i;
        }
        if (index < 0) return null;
        var row = frame.rows[index];
        if (row == null || !ItemStack.matches(row.witness, stack)) return null;
        var result = new ArrayList<>(original);
        result.add(total(row.total));
        if (row.actor != null)
            result.add(elapsed(row.time, System.currentTimeMillis(), row.actor));
        return result;
    }

    static Component total(long total) {
        // Original Refined Storage formats the complete quantity with US grouping.
        return Component.translatableWithFallback(TRANSLATION + "total", "%s total",
                NumberFormat.getIntegerInstance(Locale.US).format(total)).withStyle(ChatFormatting.GRAY);
    }

    static Component elapsed(long time, long now, String actor) {
        long diff = Math.max(0, now - time);
        long second = 1000, minute = second * 60, hour = minute * 60, day = hour * 24;
        long week = day * 7, year = day * 365;
        if (diff / second <= 10)
            return Component.translatableWithFallback(TRANSLATION + "last_modified.just_now",
                    "Last modified just now by %s", actor).withStyle(ChatFormatting.GRAY);
        String unit;
        long amount;
        if (diff < minute) { unit = "second"; amount = diff / second; }
        else if (diff < hour) { unit = "minute"; amount = diff / minute; }
        else if (diff < day) { unit = "hour"; amount = diff / hour; }
        else if (diff < week) { unit = "day"; amount = diff / day; }
        else if (diff < year) { unit = "week"; amount = diff / week; }
        else { unit = "year"; amount = diff / year; }
        if (amount != 1) unit += "s";
        return Component.translatableWithFallback(TRANSLATION + "last_modified." + unit,
                "Last modified %s " + unit + " ago by %s", amount, actor).withStyle(ChatFormatting.GRAY);
    }

    /** Local to an existing open search token, never saved or shared across other screens. */
    static final class LocalQueries {
        private final List<String> saved = new ArrayList<>();
        private int index = -1;

        void save(String text) {
            if (text.trim().isEmpty() || (!saved.isEmpty() && saved.getLast().equals(text))) return;
            saved.add(text);
        }

        String older() {
            if (saved.isEmpty()) return "";
            index = index == -1 ? saved.size() - 1 : Math.max(index - 1, 0);
            return saved.get(index);
        }

        String newer() {
            if (index == -1) return "";
            if (++index == saved.size()) { index = -1; return ""; }
            return saved.get(index);
        }
    }
}
