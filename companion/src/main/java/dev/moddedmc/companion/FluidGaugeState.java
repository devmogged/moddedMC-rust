package dev.moddedmc.companion;

import java.util.Locale;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;

/** Read-only presentation of the existing live gauge marker; never an inventory authority. */
record FluidGaugeState(String fluid, int amount, int capacity) {
    static FluidGaugeState read(CompoundTag state) {
        if (state.getIntOr("fluid_gauge_version", 0) != 1 || state.getIntOr("plain_fluid", 0) != 1) return null;
        int amount = state.getIntOr("amount", -1);
        int capacity = state.getIntOr("capacity", 0);
        String fluid = state.getStringOr("fluid_id", "unsupported");
        if (amount < 0 || capacity <= 0 || (amount == 0) != fluid.isEmpty()) return null;
        // Preserve the original marker for registered, XP and unknown fluid renderers.
        if (!fluid.isEmpty() && !fluid.equals("minecraft:water") && !fluid.equals("minecraft:lava")) return null;
        return new FluidGaugeState(fluid, amount, capacity);
    }

    int filledHeight(int height) {
        // Use released in-range float truncation; clip the legacy over-capacity display only.
        return (int) (height * ((float) Math.min(amount, capacity) / capacity));
    }

    Component name() {
        return switch (fluid) {
            case "minecraft:water" -> Component.translatable("block.minecraft.water");
            case "minecraft:lava" -> Component.translatable("block.minecraft.lava");
            default -> Component.literal("Empty");
        };
    }

    String amountText() {
        return String.format(Locale.ROOT, "%,d / %,d mB", amount, capacity);
    }

    String capacityText() {
        return String.format(Locale.ROOT, "%,d mB out of %,d mB", amount, capacity);
    }
}
