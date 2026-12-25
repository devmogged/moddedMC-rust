package dev.moddedmc.companion;

import java.util.IdentityHashMap;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.ImageButton;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.resources.Identifier;

/** Released panel and optional external button offsets for the real native worn screen. */
final class WornCargoPanel {
    static final Identifier ORIGINAL =
            Identifier.fromNamespaceAndPath("quark", "textures/misc/backpack_gui.png");
    private static final Identifier STOCK =
            Identifier.withDefaultNamespace("textures/gui/container/inventory.png");
    private final Map<Button, Integer> patchouli = new IdentityHashMap<>();

    /**
     * Draw panel only. The caller still performs the real native player model,
     * crafting book, title and slot rendering. Returns true only when the
     * exact declared original GUI image is actually present, not on fallback.
     */
    static boolean draw(Minecraft client, GuiGraphicsExtractor graphics, int left, int top) {
        if (client.getResourceManager().getResource(ORIGINAL).isPresent()) {
            slice(graphics, ORIGINAL, left, top, 0, WornCargoLayout.IMAGE_HEIGHT);
            return true;
        }
        // Actual stock inventory art only, not a synthetic Quark texture or
        // evidence of original visual parity. The native real cargo layout
        // remains usable when the exact authorized released image is absent.
        if (client.getResourceManager().getResource(STOCK).isPresent()) {
            slice(graphics, STOCK, left, top, 0, 83);
            slice(graphics, STOCK, left, top + 83, 83, 54);
            slice(graphics, STOCK, left, top + 137, 137, 4);
            slice(graphics, STOCK, left, top + 141, 83, 83);
        }
        return false;
    }

    private static void slice(GuiGraphicsExtractor graphics, Identifier texture,
                              int x, int y, int v, int height) {
        graphics.blit(RenderPipelines.GUI_TEXTURED, texture, x, y, 0, v,
                WornCargoLayout.IMAGE_WIDTH, height, 256, 256);
    }

    void initButtons(Iterable<?> controls) {
        patchouli.clear();
        for (Object control : controls) {
            if (control instanceof Button button
                    && button.getClass().getName().contains("GuiButtonInventoryBook")
                    && !patchouli.containsKey(button)) {
                button.setY(button.getY() - 29);
                patchouli.put(button, button.getY());
            }
        }
    }

    void tickButtons() {
        patchouli.forEach((button, y) -> button.setY(y));
    }

    void moveStaticCharmButtons(Iterable<?> controls, int screenHeight) {
        for (Object control : controls) {
            if (control instanceof ImageButton button && button.getY() == screenHeight / 2 - 22)
                button.setY(button.getY() - 29);
        }
    }
}
