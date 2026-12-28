package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.WornCargoContainerId;
import dev.moddedmc.companion.mixin.WornCargoPlayerMenu;
import dev.moddedmc.companion.mixin.WornCargoScreenSize;
import java.util.function.Predicate;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import net.minecraft.client.gui.screens.social.EntityPortraitWidget;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.util.Prediction;
import net.minecraft.world.SimpleContainer;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.InventoryMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;

/**
 * A real native player crafting InventoryMenu with its released 27 appended
 * slots. Never install a generic chest window or invent server-owned content.
 */
final class WornCargoInventory {
    private WornCargoInventory() {}

    static Prepared prepare(Minecraft client, InventoryScreen source, int sync,
                            Predicate<ItemStack> admission) {
        var player = client.player;
        if (player == null || sync < 1 || sync > 100 || client.gui.screen() != source
                || source.getMenu() != player.inventoryMenu || player.containerMenu != player.inventoryMenu)
            return null;
        var base = player.inventoryMenu;
        var menu = new Menu(player, sync, admission);
        Screen screen;
        // InventoryScreen's real native recipe book is built from inventoryMenu
        // in its constructor. This is the exact released construction strategy.
        // Restore the ordinary E menu even if native construction fails.
        var access = (WornCargoPlayerMenu) (Object) player;
        access.moddedmc$wornInventoryMenu(menu);
        try {
            screen = new Screen(player);
        } finally {
            access.moddedmc$wornInventoryMenu(base);
            // 26.4 also assigns containerMenu in the InventoryScreen constructor.
            // Keep the offer provisional until the server acknowledges it.
            if (player.containerMenu == menu) player.containerMenu = base;
        }
        if (screen.getMenu() != menu || player.containerMenu != base || client.gui.screen() != source)
            return null;
        return new Prepared(player, source, base, menu, screen);
    }

    record Prepared(LocalPlayer player, InventoryScreen source, InventoryMenu base,
                    InventoryMenu menu, InventoryScreen screen) {
        boolean install(Minecraft client) {
            if (client.player != player || client.gui.screen() != source
                    || player.inventoryMenu != base || player.containerMenu != base) return false;
            // The server already moved the actual full native grid/cursor in
            // its accepted physical settlement. Only now install the local
            // native screen and let real 73-slot content synchronize it.
            var cursor = base.getCarried().copy();
            player.containerMenu = menu;
            boolean installed = false;
            try {
                menu.setCarried(cursor);
                client.gui.setScreen(screen);
                installed = client.gui.screen() == screen && player.containerMenu == menu;
                return installed;
            } finally {
                if (!installed) {
                    if (player.containerMenu == menu) player.containerMenu = base;
                    if (client.gui.screen() == screen) client.gui.setScreen(source);
                }
            }
        }
    }

    private static final class Menu extends InventoryMenu {
        Menu(LocalPlayer player, int sync, Predicate<ItemStack> admission) {
            super(player.getInventory(), false, player);
            ((WornCargoContainerId) (Object) this).moddedmc$wornContainerId(sync);
            WornCargoLayout.attach(this, new SimpleContainer(WornCargoLayout.CARGO),
                    this::addSlot, admission);
        }

        private static int armorIndex(EquipmentSlot slot) {
            return switch (slot) {
                case HEAD -> 5;
                case CHEST -> 6;
                case LEGS -> 7;
                case FEET -> 8;
                default -> -1;
            };
        }

        @Override
        public ItemStack quickMoveStack(Player player, int index) {
            final int invStart = 9, invEnd = 36, hotbarEnd = 45,
                    cargoStart = 46, cargoEnd = 73;
            if (index < 0 || index >= slots.size()) return ItemStack.EMPTY;
            Slot slot = getSlot(index);
            if (!slot.hasItem()) return ItemStack.EMPTY;
            var stack = slot.getItem();
            var original = stack.copy();
            EquipmentSlot type = player.getEquipmentSlotForItem(stack);
            int equip = armorIndex(type);

            // Exact released priority and short-circuit groups. The actual
            // native outer quick-move loop may repeat a partial positive result.
            if (index < invStart || index == hotbarEnd) {
                if (!moveItemStackTo(stack, invStart, hotbarEnd, false)
                        && !moveItemStackTo(stack, cargoStart, cargoEnd, false))
                    return ItemStack.EMPTY;
                if (index == 0) slot.onQuickCraft(stack, original);
            } else if (equip >= 0 && !getSlot(equip).hasItem()) {
                if (!moveItemStackTo(stack, equip, equip + 1, false)) return ItemStack.EMPTY;
            } else if (type == EquipmentSlot.OFFHAND && !getSlot(hotbarEnd).hasItem()) {
                if (!moveItemStackTo(stack, hotbarEnd, hotbarEnd + 1, false)) return ItemStack.EMPTY;
            } else if (index < invEnd) {
                if (!moveItemStackTo(stack, cargoStart, cargoEnd, false)
                        && !moveItemStackTo(stack, invEnd, hotbarEnd, false)) return ItemStack.EMPTY;
            } else if (index < hotbarEnd) {
                if (!moveItemStackTo(stack, invStart, invEnd, false)
                        && !moveItemStackTo(stack, cargoStart, cargoEnd, false)) return ItemStack.EMPTY;
            } else if (!moveItemStackTo(stack, invEnd, hotbarEnd, false)
                    && !moveItemStackTo(stack, invStart, invEnd, false)) {
                return ItemStack.EMPTY;
            }

            if (stack.isEmpty()) slot.set(ItemStack.EMPTY);
            else slot.setChanged();
            if (stack.getCount() == original.getCount()) return ItemStack.EMPTY;
            slot.onTake(player, stack);
            if (index == 0) player.drop(stack, false, Prediction.PREDICTED);
            return original;
        }

        private static ItemStack counted(ItemStack stack, int count) {
            var result = stack.copy();
            result.setCount(count);
            return result;
        }

        @Override
        protected boolean moveItemStackTo(ItemStack stack, int start, int end, boolean reverse) {
            boolean changed = false;
            int step = reverse ? -1 : 1;
            int first = reverse ? end - 1 : start;
            if (stack.isStackable()) {
                for (int i = first; !stack.isEmpty() && i >= start && i < end; i += step) {
                    var slot = getSlot(i);
                    var other = slot.getItem();
                    if (other.isEmpty()) continue;
                    int maximum = Math.min(stack.getMaxStackSize(), slot.getMaxStackSize());
                    int offered = Math.min(maximum, stack.getCount());
                    if (!slot.mayPlace(counted(stack, offered))
                            || !ItemStack.isSameItemSameComponents(stack, other)) continue;
                    int accepted = Math.min(stack.getCount(), Math.max(0, maximum - other.getCount()));
                    if (accepted > 0) {
                        stack.shrink(accepted);
                        other.grow(accepted);
                        slot.set(other);
                        changed = true;
                    }
                }
            }
            for (int i = first; !stack.isEmpty() && i >= start && i < end; i += step) {
                var slot = getSlot(i);
                if (!slot.getItem().isEmpty()) continue;
                int maximum = Math.min(stack.getMaxStackSize(), slot.getMaxStackSize());
                int offered = Math.min(maximum, stack.getCount());
                if (offered > 0 && slot.mayPlace(counted(stack, offered))) {
                    slot.set(stack.split(offered));
                    changed = true;
                }
            }
            return changed;
        }
    }

    private static final class Screen extends InventoryScreen {
        private final WornCargoPanel panel = new WornCargoPanel();

        Screen(LocalPlayer player) {
            super(player);
        }

        @Override
        public void init() {
            ((WornCargoScreenSize) (Object) this).moddedmc$wornImageHeight(WornCargoLayout.IMAGE_HEIGHT);
            super.init();
            panel.initButtons(children());
        }

        @Override
        public void containerTick() {
            panel.tickButtons();
            super.containerTick();
            // Paid owner exit is the negotiated native server decision and
            // existing actual close packet, not local cargo-copy inference.
        }

        @Override
        public void extractBackground(GuiGraphicsExtractor graphics) {
            WornCargoPanel.draw(minecraft, graphics, leftPos, topPos);
            EntityPortraitWidget.extractEntityInInventoryFollowsMouse(graphics,
                    leftPos + 26, topPos + 8, leftPos + 75, topPos + 78,
                    30.0f, 0.0625f, minecraft.player);
            panel.moveStaticCharmButtons(children(), height);
        }
    }
}
