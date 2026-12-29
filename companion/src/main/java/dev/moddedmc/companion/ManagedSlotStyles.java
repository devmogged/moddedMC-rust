package dev.moddedmc.companion;

import java.util.ArrayDeque;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.core.component.DataComponents;
import net.minecraft.util.CommonColors;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.DyeColor;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;

/** Read-only projected samples, explicitly enabled for the current native view. */
public final class ManagedSlotStyles {
    public interface View {
        void moddedmc$attachSlotStyles(Open open);
        ManagedSlotStyles moddedmc$slotStyles();
    }

    public record Open(int menu, long samples, long gestures) {
        boolean valid(int count) {
            return menu > 0 && menu <= 255 && count > 0 && count <= 54 && samples != 0
                    && (samples | gestures) >>> count == 0;
        }
    }

    public record Decoration(int color, int inset, boolean sampleOnly) {}

    private final Open open;
    private final SettingsSweep settingsSweep = new SettingsSweep();
    private final CustomData[] stamps = new CustomData[54];
    private final Decoration[] styles = new Decoration[54];

    public ManagedSlotStyles(Open open) { this.open = open; }

    public static boolean nativeGesture(Screen screen, int slot) {
        return screen instanceof View view && view.moddedmc$slotStyles() != null
                && slot >= 0 && slot < 54
                && (view.moddedmc$slotStyles().open.gestures() & (1L << slot)) != 0;
    }

    // A settings sweep is a stricter opt-in than the existing projected click.
    // The server-generated style subfield is cleared/replaced by other views;
    // neither a title nor arbitrary cargo data can enroll a slot by itself.
    private boolean admitsSweepSlot(int menu, Slot slot) {
        int index = slot.index;
        long rows = open.gestures();
        // Storage opts in only a compact physical prefix, with optional
        // decoration-only No Sort swatch. The swatch cannot be swept.
        boolean ordinaryRows = rows != 0 && rows >>> 49 == 0 && (rows & (rows + 1)) == 0
                && (open.samples() == rows || open.samples() == (rows | (1L << 52)));
        return ordinaryRows && open.menu() == menu && index >= 0 && index < 49 && slot.isActive()
                && (rows & (1L << index)) != 0 && (open.samples() & (1L << index)) != 0;
    }

    public int settingsSweepState(int menu, Slot slot) {
        if (!admitsSweepSlot(menu, slot)) return 0;
        var data = slot.getItem().get(DataComponents.CUSTOM_DATA);
        if (data == null) return 0;
        int state = data.copyTag().getCompoundOrEmpty("moddedmc:managed_slot_style")
                .getIntOr("settings_sweep", 0);
        return state >= 1 && state <= 3 ? state : 0;
    }

    public SettingsSweep settingsSweep() { return settingsSweep; }

    /** A bounded sequence of actual hovered sample visits in one native view.
     * Send only one at a time; a newly received revision and exact selected
     * state must acknowledge it before the next visit can be sent. */
    public final class SettingsSweep {
        public record Visit(int slot, int button, int selectedState, boolean clearsEmpty, ItemStack sample) {}
        private final ArrayDeque<Visit> queued = new ArrayDeque<>();
        private long visited;
        private int held = -1;
        private boolean aborted;
        private Visit pending;
        private int sentRevision, waitTicks;

        public void cancel() {
            held = -1;
            visited = 0;
            aborted = false;
            queued.clear();
            pending = null;
            waitTicks = 0;
        }

        // Keep swallowing the captured physical drag until button release even
        // if a stale/failed visit clears the queue. Never fall back to QuickCraft.
        public void abort() {
            aborted = true;
            queued.clear();
            pending = null;
            waitTicks = 0;
        }

        // A new gesture must never send another visit while a previous
        // accepted click is still awaiting its actual server projection.
        // Drop its unsent suffix, and swallow this press until release.
        public void begin(int button) {
            if (pending != null) {
                held = button;
                visited = 0;
                aborted = true;
                queued.clear();
                return;
            }
            cancel();
            if (button == 0 || button == 1) held = button;
        }

        public void interrupt() {
            held = -1;
            aborted = true;
            queued.clear();
            visited = 0;
        }

        public boolean capturing() { return held >= 0; }

        public boolean dragging(int button) { return capturing() && held == button; }

        public void visit(int menu, Slot slot) {
            if (held < 0 || aborted) return;
            int state = settingsSweepState(menu, slot);
            if (state == 0) return;
            long bit = 1L << slot.index;
            if ((visited & bit) != 0) return;
            visited |= bit;
            int selectedState = held == 0 ? 2 : 1;
            // Left/right setters are idempotent. Already-correct cells do not
            // require a click or a synthetic acknowledgement.
            if ((state == 3 ? 2 : state) != selectedState)
                queued.addLast(new Visit(slot.index, held, selectedState,
                        state == 3 && selectedState == 1, slot.getItem().copy()));
        }

        public boolean release(int button) {
            if (!dragging(button)) return false;
            held = -1;
            return true;
        }

        public Visit next(AbstractContainerMenu menu, boolean tick) {
            if (menu.containerId != open.menu()) {
                abort();
                return null;
            }
            if (pending != null) {
                Slot slot = menu.getSlot(pending.slot());
                int state = settingsSweepState(menu.containerId, slot);
                boolean clearedEmpty = pending.clearsEmpty() && admitsSweepSlot(menu.containerId, slot)
                        && slot.getItem().isEmpty();
                if (menu.getStateId() != sentRevision && menu.getCarried().isEmpty()
                        && ((state == 3 ? 2 : state) == pending.selectedState() || clearedEmpty)) {
                    pending = null;
                    waitTicks = 0;
                } else {
                    if (tick && ++waitTicks >= 20) abort();
                    return null;
                }
            }
            if (aborted || queued.isEmpty()) return null;
            if (!menu.getCarried().isEmpty()) {
                abort();
                return null;
            }
            Visit visit = queued.removeFirst();
            Slot slot = menu.getSlot(visit.slot());
            int state = settingsSweepState(menu.containerId, slot);
            if (state == 0 || (state == 3 ? 2 : state) == visit.selectedState()
                    || !ItemStack.matches(slot.getItem(), visit.sample())) {
                // Stale/refused/changed view: do not retarget, repeat or send a later visit.
                abort();
                return null;
            }
            pending = visit;
            sentRevision = menu.getStateId();
            waitTicks = 0;
            return visit;
        }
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
        int argb = alpha << 24 | CommonColors.TEXTURE_TINT_COLORS.pick(DyeColor.byId(dye)) & 0x00ffffff;
        return new Decoration(argb, inset, style.getBooleanOr("sample_only", false));
    }
}
