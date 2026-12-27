package dev.moddedmc.companion;

import java.util.ArrayList;
import java.util.Locale;
import java.util.function.Predicate;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;

/** Local presentation of the exact physical indices admitted by the current server menu. */
public final class PhysicalInventorySearch {
    public interface View {
        void moddedmc$attachPhysicalSearch(Open open);
    }

    public record Open(int menu, long token, String input, int limit, long slots) {
        boolean valid() {
            return menu > 0 && menu <= 255 && token > 0 && slots > 0 && slots >>> 54 == 0
                    && limit >= 1 && limit <= 256 && input != null && input.length() <= limit
                    && input.chars().noneMatch(Character::isISOControl);
        }
    }

    private final ChestMenu menu;
    private final Open open;
    private final Runnable refreshSlots;
    private final ArrayList<Slot> originals = new ArrayList<>();
    private CatalogueSearch widget;
    private String prior;
    private int revision = -1;
    private Predicate<ItemStack> matches = item -> true;

    public PhysicalInventorySearch(ChestMenu menu, Open open, Runnable refreshSlots) {
        this.refreshSlots = refreshSlots;
        this.menu = menu;
        this.open = open;
        for (int index = 0; index < menu.getRowCount() * 9; ++index) {
            if ((open.slots() & (1L << index)) != 0) {
                var slot = menu.getSlot(index);
                if (slot.isActive()) originals.add(slot);
            }
        }
    }

    public boolean supported() {
        return !originals.isEmpty() && originals.size() == Long.bitCount(open.slots());
    }

    public CatalogueSearch widget(Font font, int x, int y, int width) {
        var openText = new NativeScreens.Message(open.menu(), open.token(), null, null, open.input(), open.limit());
        widget = new CatalogueSearch(font, x, y, width, 12, openText, widget);
        update();
        return widget;
    }

    public CatalogueSearch current() { return widget; }

    public void tick() {
        if (widget == null) return;
        widget.tickSearch();
        update();
    }

    public void restore() {
        for (var original : originals) {
            if (menu.getSlot(original.index) instanceof SearchSlot slot && slot.original == original)
                menu.slots.set(original.index, original);
        }
    }

    private void update() {
        String query = widget.getValue();
        boolean changed = !query.equals(prior);
        int state = menu.getStateId();
        if (!changed && (query.trim().isEmpty() || revision == state)) return;
        revision = state;
        if (changed) {
            prior = query;
            matches = compile(query);
        }
        if (query.trim().isEmpty()) {
            restore();
            if (changed) refreshSlots.run();
            return;
        }
        int next = 0;
        boolean replaced = false;
        for (var original : originals) {
            boolean visible = matches.test(original.getItem());
            Slot spot = visible ? originals.get(next++) : original;
            Slot old = menu.getSlot(original.index);
            if (old instanceof SearchSlot previous && previous.original == original
                    && previous.visible == visible && previous.x == spot.x && previous.y == spot.y)
                continue;
            menu.slots.set(original.index, new SearchSlot(original, spot.x, spot.y, visible));
            replaced = true;
        }
        if (replaced) refreshSlots.run();
    }

    private static Predicate<ItemStack> compile(String query) {
        var needles = new ArrayList<Predicate<ItemStack>>();
        for (var word : query.trim().toLowerCase(Locale.ROOT).split(" ")) {
            if (word.isEmpty()) continue;
            if (word.charAt(0) == '@') {
                String namespace = word.substring(1);
                needles.add(stack -> namespace.isEmpty() || namespace(stack).contains(namespace));
            } else if (word.charAt(0) == '#') {
                String lore = word.substring(1);
                needles.add(stack -> Screen.getTooltipFromItem(Minecraft.getInstance(), stack).stream()
                        .anyMatch(line -> line.getString().toLowerCase(Locale.ROOT).contains(lore)));
            } else {
                needles.add(stack -> stack.getHoverName().getString().toLowerCase(Locale.ROOT).contains(word));
            }
        }
        return stack -> !stack.isEmpty() && needles.stream().allMatch(needle -> needle.test(stack));
    }

    private static String namespace(ItemStack item) {
        // Registered pack items can be carried by a vanilla item in this client.
        // Prefer that logical model when present, without changing the underlying stack.
        Identifier model = item.get(DataComponents.ITEM_MODEL);
        return (model != null ? model : BuiltInRegistries.ITEM.getKey(item.getItem())).getNamespace();
    }

    private static final class SearchSlot extends Slot {
        final Slot original;
        final boolean visible;

        SearchSlot(Slot original, int x, int y, boolean visible) {
            super(original.container, original.getContainerSlot(), x, y, original.getSection());
            this.original = original;
            this.visible = visible;
            index = original.index;
        }

        @Override public boolean isActive() { return visible && original.isActive(); }
        @Override public boolean isFake() { return original.isFake(); }
        @Override public boolean isHighlightable() { return original.isHighlightable(); }
        @Override public boolean mayPlace(ItemStack stack) { return original.mayPlace(stack); }
        @Override public boolean mayPickup(Player player) { return original.mayPickup(player); }
        @Override public boolean allowModification(Player player) { return original.allowModification(player); }
        @Override public ItemStack getItem() { return original.getItem(); }
        @Override public ItemStack remove(int amount) { return original.remove(amount); }
        @Override public void set(ItemStack stack) { original.set(stack); }
        @Override public void setByPlayer(ItemStack stack, ItemStack previous) { original.setByPlayer(stack, previous); }
        @Override public void setChanged() { original.setChanged(); }
        @Override public void onTake(Player player, ItemStack stack) { original.onTake(player, stack); }
        @Override public Identifier getNoItemIcon() { return original.getNoItemIcon(); }
        @Override public int getMaxStackSize() { return original.getMaxStackSize(); }
        @Override public int getMaxStackSize(ItemStack stack) { return original.getMaxStackSize(stack); }
    }
}
