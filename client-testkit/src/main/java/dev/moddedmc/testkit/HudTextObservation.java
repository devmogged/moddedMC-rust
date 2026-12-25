package dev.moddedmc.testkit;

import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.network.chat.Component;

/** Actual component text submitted by the HUD. Test-only, no Companion internals. */
public final class HudTextObservation {
    public record Line(String text, int fromCenter, int fromBottom) {}

    private static List<Line> pending;
    private static List<Line> current = List.of();
    private HudTextObservation() {}

    public static void begin(boolean hidden) {
        if (hidden) {
            current = List.of();
            pending = null;
        } else {
            pending = new ArrayList<>();
        }
    }

    public static void text(GuiGraphicsExtractor graphics, Component text, int x, int y) {
        if (pending != null && pending.size() < 128) {
            pending.add(new Line(text.getString(), x - graphics.guiWidth() / 2, graphics.guiHeight() - y));
        }
    }

    public static void end() {
        if (pending != null) current = List.copyOf(pending);
        pending = null;
    }

    public static List<Line> current() { return current; }
}
