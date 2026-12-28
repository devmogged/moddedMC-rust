package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.WornCargoSlotPosition;
import java.util.function.Function;
import java.util.function.Predicate;
import net.minecraft.world.Container;
import net.minecraft.world.inventory.InventoryMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;

/**
 * Actual released player-menu slot geometry, never a generic chest screen.
 * Apply only to a freshly constructed private native InventoryMenu before
 * installing it as the actual server-confirmed client menu. The native
 * addSlot callback must update the menu's full tracked/revision lists.
 */
final class WornCargoLayout {
    static final int BASE = 46, CARGO = 27, TOTAL = BASE + CARGO;
    static final int EXTRA_HEIGHT = 58, IMAGE_WIDTH = 176, IMAGE_HEIGHT = 224;

    private WornCargoLayout() {}

    static void attach(InventoryMenu menu, Container cargo,
                       Function<Slot, Slot> nativeAddSlot,
                       Predicate<ItemStack> predictedAdmission) {
        if (menu.slots.size() != BASE || cargo.getContainerSize() != CARGO)
            throw new IllegalArgumentException("invalid fresh native player cargo menu");
        for (int index = 0; index < BASE; index++) {
            if (menu.getSlot(index).index != index)
                throw new IllegalArgumentException("native player menu wire order changed");
        }
        var anchor = menu.getSlot(9);
        int left = anchor.x, top = anchor.y;

        // Retain each actual native slot object, specialized crafting/result,
        // armor, offhand and native inventory admission. Do not reconstruct
        // native slots with generic chest behavior. Only 9..44 are shifted.
        for (int index = 9; index < 45; index++) {
            var slot = menu.getSlot(index);
            ((WornCargoSlotPosition) (Object) slot).moddedmc$wornCargoY(slot.y + EXTRA_HEIGHT);
        }

        // Actual local native slots are appended with native addSlot so
        // client received contents/revision/cursor still use real vanilla
        // slot IDs. predictedAdmission is the server-declared released tag
        // projection, never an independently authoritative local inventory.
        for (int row = 0; row < 3; row++) {
            for (int column = 0; column < 9; column++) {
                int index = row * 9 + column;
                var slot = new Slot(cargo, index, left + 18 * column, top + 18 * row, Slot.Section.CONTAINER) {
                    @Override public boolean mayPlace(ItemStack stack) {
                        return predictedAdmission.test(stack) && super.mayPlace(stack);
                    }
                };
                var added = nativeAddSlot.apply(slot);
                if (added != slot || added.index != BASE + index
                        || menu.getSlot(BASE + index) != slot)
                    throw new IllegalStateException("native worn cargo slot tracking refused");
            }
        }
        if (menu.slots.size() != TOTAL)
            throw new IllegalStateException("native worn cargo menu was not fully appended");
    }
}
