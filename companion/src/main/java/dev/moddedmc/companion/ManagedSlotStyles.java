package dev.moddedmc.companion;

import net.minecraft.client.gui.screens.Screen;
import net.minecraft.core.component.DataComponents;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.DyeColor;
import net.minecraft.world.item.component.CustomData;

/** Read-only projected samples, explicitly enabled for the current native view. */
public final class ManagedSlotStyles {
    public interface View {
        void moddedmc$attachSlotStyles(Open open);
        ManagedSlotStyles moddedmc$slotStyles();
    }

    public record Open(int menu, long samples, long gestures, long sweep, long token) {
        boolean valid(int count) {
            return menu > 0 && menu <= 255 && count > 0 && count <= 54 && samples != 0
                    && (samples | gestures | sweep) >>> count == 0
                    && (sweep == 0 && token == 0 || sweep != 0 && token != 0
                            && (sweep & ~gestures) == 0 && (gestures & ~samples) == 0);
        }
    }

    public record Decoration(int color, int inset, boolean sampleOnly) {}

    private final Open open;
    private int sequence;
    private final CustomData[] stamps = new CustomData[54];
    private final Decoration[] styles = new Decoration[54];

    public ManagedSlotStyles(Open open) { this.open = open; }

    public static boolean nativeGesture(Screen screen, int slot) {
        return screen instanceof View view && view.moddedmc$slotStyles() != null
                && slot >= 0 && slot < 54
                && (view.moddedmc$slotStyles().open.gestures() & (1L << slot)) != 0;
    }

    public boolean sweepSlot(int menu, int slot) {
        return menu == open.menu() && slot >= 0 && slot < 54
                && (open.sweep() & (1L << slot)) != 0;
    }

    public void sendSweep(int revision, long mask, int button) {
        if (sequence == Integer.MAX_VALUE || Long.bitCount(mask) < 2 || (mask & ~open.sweep()) != 0)
            return;
        NativeScreens.settingsSweep(open.token(), ++sequence, revision, mask, button);
    }

    public Decoration get(Slot slot) {
        int index = slot.index;
        if (index < 0 || index >= styles.length || (open.samples() & (1L << index)) == 0
                || !slot.isActive()) return null;
        var data = slot.getItem().get(DataComponents.CUSTOM_DATA);
        if (data != stamps[index]) {
            stamps[index] = data;
            styles[index] = decode(data);
        }
        return styles[index];
    }

    private static Decoration decode(CustomData data) {
        if (data == null) return null;
        var style = data.copyTag().getCompoundOrEmpty("moddedmc:managed_slot_style");
        int dye = style.getIntOr("dye", -1);
        int alpha = style.getIntOr("alpha", 0);
        int inset = style.getIntOr("inset", 0);
        if (dye < 0 || dye >= 16 || alpha < 1 || alpha > 255 || inset < 0 || inset > 4) return null;
        int argb = alpha << 24 | DyeColor.byId(dye).getTextureDiffuseColor() & 0x00ffffff;
        return new Decoration(argb, inset, style.getBooleanOr("sample_only", false));
    }
}
