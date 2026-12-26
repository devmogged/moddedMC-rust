package dev.moddedmc.companion;

import com.google.gson.Gson;
import com.google.gson.JsonParser;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Versioned, bounded data supplied by the resource pack. No mod-specific code. */
public record ScreenLayout(int version, String title, int width, int height, String texture,
                           int textureWidth, int textureHeight, int containerSlots, int stateSlot,
                           List<Position> slots, Inventory inventory, List<Layer> layers,
                           List<Button> buttons, List<Label> labels, RigPreview preview, List<Vital> vitals,
                           Map<String, Atlas> atlases, TitleStyle titleStyle,
                           List<StateLabel> stateLabels, List<ColorBar> colorBars,
                           RotatingPreview rotatingPreview, String menuId, ManagedRecipeBook.Layout recipeBook,
                           NumberField numberField, PlainPanel plainPanel, FluidGauge fluidGauge) {
    public record Position(int index, int x, int y, String hideWhen, String frame, boolean scrollCount,
                           String emptyHint) {}
    public record Inventory(int x, int y, int hotbarY) {}
    public record Layer(int x, int y, int u, int v, int width, int height,
                        String fill, String visibleWhen, boolean horizontal, Integer emptySlot) {}
    public record Button(int slot, int x, int y, int u, int v, int hoverV, int pressedV,
                         int width, int height, String enabledWhen, String label, String atlas,
                         boolean vanilla, List<Integer> requiredSlots, Integer hoverU, Icon icon,
                         String visibleWhen, String textKey, Integer textColor, String cursorWhen, String labelKey) {
        boolean acceptsCursor(boolean cursorEmpty, boolean markerAllows) {
            return cursorEmpty || (cursorWhen != null && markerAllows);
        }
    }
    public record Icon(int u, int v, String when, int activeU, int activeV) {}
    public record NumberField(int x, int y, int width, int height) {}
    public record PlainPanel(int x, int y, int width, int height) {}
    public record FluidGauge(int slot, int x, int y, int height) {
        static final int WIDTH = 18;

        boolean overlaps(int otherX, int otherY, int otherWidth, int otherHeight) {
            return x < otherX + otherWidth && x + WIDTH > otherX
                    && y < otherY + otherHeight && y + height > otherY;
        }

        boolean contains(double mouseX, double mouseY) {
            return mouseX >= x && mouseX < x + WIDTH && mouseY >= y && mouseY < y + height;
        }

        boolean containsSlot(Position position) {
            return position.x >= x && position.x + 16 <= x + WIDTH
                    && position.y >= y && position.y + 16 <= y + height;
        }
    }
    public record Label(int x, int y, int color, String text, boolean centered) {}
    public record Atlas(String texture, int width, int height) {}
    public record TitleStyle(int x, int y, int color, boolean hidden) {}
    public record StateLabel(int x, int y, int color, String key, boolean centered) {}
    public record ColorBar(int x, int y, int width, int height, int background, int foreground,
                           String fill, String visibleWhen) {}
    public record PreviewChoice(String model, float scale, int offsetX, int offsetY) {}
    public record RotatingPreview(int slot, int x, int y, int width, int height,
                                  float degreesPerTick, Map<String, PreviewChoice> choices) {}

    Atlas buttonAtlas(Button button) {
        return button.atlas() == null ? new Atlas(texture, textureWidth, textureHeight)
                : atlases == null ? null : atlases.get(button.atlas());
    }
    public record RigPreview(String model, int x, int y, int width, int height, int scale) {}
    public record Vital(String kind, int x, int y, int iconU, int iconV, int barU, int barV,
                        int fillU, int fillV, int valueX) {}

    public static ScreenLayout parse(String json, String id) {
        try {
            var entry = JsonParser.parseString(json).getAsJsonObject().get(id);
            var layout = new Gson().fromJson(entry, ScreenLayout.class);
            return layout != null && layout.valid() ? layout : null;
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private boolean valid() {
        if (version != 1 || title == null || title.length() > 256
                || (menuId != null && !identifier(menuId))
                || width < 1 || width > 512 || height < 1 || height > 512
                || containerSlots < 9 || containerSlots > 54
                || containerSlots % 9 != 0 || stateSlot < -1 || stateSlot >= containerSlots
                || slots == null || inventory == null || layers == null || buttons == null || labels == null
                || slots.size() > 54 || layers.size() > 64 || buttons.size() > 54 || labels.size() > 64) return false;
        if (plainPanel == null) {
            if (fluidGauge != null || !texturePath(texture) || textureWidth < width || textureWidth > 4096
                    || textureHeight < height || textureHeight > 4096) return false;
        } else if (fluidGauge == null || texture != null || textureWidth != 0 || textureHeight != 0
                || !fits(plainPanel.x, plainPanel.y, plainPanel.width, plainPanel.height, width, height)
                || !layers.isEmpty() || (atlases != null && !atlases.isEmpty())
                || preview != null || vitals != null || rotatingPreview != null
                || (stateLabels != null && !stateLabels.isEmpty()) || (colorBars != null && !colorBars.isEmpty())
                || recipeBook != null || numberField != null || !buttons.isEmpty()) return false;
        if (fluidGauge != null && (stateSlot < 0 || fluidGauge.slot != stateSlot
                || recipeBook != null || numberField != null
                || fluidGauge.height < 18 || fluidGauge.height > 256
                || !fits(fluidGauge.x, fluidGauge.y, FluidGauge.WIDTH, fluidGauge.height, width, height)
                || plainPanel == null || fluidGauge.x < plainPanel.x || fluidGauge.y < plainPanel.y
                || fluidGauge.x + 24 + 16 > plainPanel.x + plainPanel.width
                || fluidGauge.y + Math.max(fluidGauge.height, 22) > plainPanel.y + plainPanel.height)) return false;
        if (recipeBook != null && (stateSlot < 0 || !recipeBook.valid(width, height, containerSlots))) return false;
        if (numberField != null && (recipeBook != null || numberField.width < 12 || numberField.height < 10
                || !fits(numberField.x, numberField.y, numberField.width, numberField.height, width, height))) return false;
        if (atlases != null && (atlases.size() > 16 || atlases.entrySet().stream().anyMatch(entry -> {
            var atlas = entry.getValue();
            return !key(entry.getKey()) || atlas == null || !texturePath(atlas.texture())
                    || atlas.width() < 1 || atlas.width() > 4096 || atlas.height() < 1 || atlas.height() > 4096;
        }))) return false;
        Set<Integer> used = new HashSet<>();
        for (var slot : slots) {
            if (slot == null || slot.index < 0 || slot.index >= containerSlots
                    || !fits(slot.x, slot.y, 16, 16, width, height)
                    || (slot.index == stateSlot && (fluidGauge == null || !fluidGauge.containsSlot(slot)
                            || slot.hideWhen != null || slot.frame != null || slot.scrollCount || slot.emptyHint != null))
                    || (fluidGauge != null && slot.index != stateSlot && fluidGauge.overlaps(slot.x, slot.y, 16, 16))
                    || !used.add(slot.index) || !key(slot.hideWhen)) return false;
            if (slot.emptyHint != null && (slot.emptyHint.isBlank() || slot.emptyHint.length() > 256)) return false;
            if (slot.frame != null) {
                var frame = atlases == null ? null : atlases.get(slot.frame);
                if (frame == null || frame.width() != 18 || frame.height() != 18
                        || !fits(slot.x - 1, slot.y - 1, 18, 18, width, height)) return false;
            }
        }
        if (!fits(inventory.x, inventory.y, 160, 52, width, height)
                || !fits(inventory.x, inventory.hotbarY, 160, 16, width, height)
                || (fluidGauge != null && (!used.contains(stateSlot)
                    || fluidGauge.overlaps(inventory.x, inventory.y, 160, 52)
                    || fluidGauge.overlaps(inventory.x, inventory.hotbarY, 160, 16)))) return false;
        for (var layer : layers) {
            if (!fits(layer.x, layer.y, layer.width, layer.height, width, height)
                    || !fits(layer.u, layer.v, layer.width, layer.height, textureWidth, textureHeight)
                    || !key(layer.fill) || !key(layer.visibleWhen)
                    || (layer.horizontal && layer.fill == null)
                    || (layer.emptySlot != null && !used.contains(layer.emptySlot))) return false;
        }
        for (var button : buttons) {
            var atlas = buttonAtlas(button);
            if (button.slot < 0 || button.slot >= containerSlots || !used.add(button.slot)
                    || !fits(button.x, button.y, button.width, button.height, width, height)
                    || (fluidGauge != null && fluidGauge.overlaps(button.x, button.y, button.width, button.height))
                    || (!button.vanilla && (atlas == null
                    || !fits(button.u, button.v, button.width, button.height, atlas.width(), atlas.height())
                    || !fits(button.hoverU == null ? button.u : button.hoverU, button.hoverV,
                            button.width, button.height, atlas.width(), atlas.height())
                    || !fits(button.u, button.pressedV, button.width, button.height, atlas.width(), atlas.height())))
                    || (button.vanilla && (button.hoverU != null || button.textKey != null))
                    || (button.textColor != null && button.textKey == null)
                    || !key(button.enabledWhen) || !key(button.visibleWhen) || !key(button.textKey)
                    || !key(button.cursorWhen) || (button.cursorWhen != null && button.slot != stateSlot)
                    || !key(button.labelKey)
                    || button.label == null || button.label.length() > 256) return false;
            if (button.icon != null) {
                var icon = button.icon;
                if (button.vanilla || !key(icon.when)
                        || !fits(icon.u, icon.v, button.width, button.height, atlas.width(), atlas.height())
                        || (icon.when != null && !fits(icon.activeU, icon.activeV, button.width,
                            button.height, atlas.width(), atlas.height()))) return false;
            }
            if (button.requiredSlots != null && (button.requiredSlots.size() > 54
                    || button.requiredSlots.stream().anyMatch(index -> index == null || index < 0
                    || index >= containerSlots || slots.stream().noneMatch(slot -> slot.index == index))
                    || new HashSet<>(button.requiredSlots).size() != button.requiredSlots.size())) return false;
        }
        for (var label : labels) {
            if (!fits(label.x, label.y, 1, 1, width, height)
                    || label.text == null || label.text.length() > 256) return false;
        }
        if (titleStyle != null && !fits(titleStyle.x, titleStyle.y, 1, 1, width, height)) return false;
        if (stateLabels != null && (stateLabels.size() > 32 || stateLabels.stream().anyMatch(label ->
                label == null || label.key == null || !key(label.key)
                        || !fits(label.x, label.y, 1, 1, width, height)))) return false;
        if (colorBars != null && (colorBars.size() > 32 || colorBars.stream().anyMatch(bar ->
                bar == null || bar.fill == null || !key(bar.fill) || !key(bar.visibleWhen)
                        || !fits(bar.x, bar.y, bar.width, bar.height, width, height)))) return false;
        if (rotatingPreview != null) {
            var p = rotatingPreview;
            if (p.slot < 0 || p.slot >= containerSlots || slots.stream().noneMatch(slot -> slot.index == p.slot)
                    || !fits(p.x, p.y, p.width, p.height, width, height)
                    || !Float.isFinite(p.degreesPerTick) || Math.abs(p.degreesPerTick) > 20
                    || p.choices == null || p.choices.isEmpty() || p.choices.size() > 64
                    || p.choices.entrySet().stream().anyMatch(entry -> {
                        var choice = entry.getValue();
                        return !identifier(entry.getKey()) || choice == null || !identifier(choice.model)
                                || !Float.isFinite(choice.scale) || choice.scale < 1 || choice.scale > 128
                                || Math.abs((long) choice.offsetX) > p.width || Math.abs((long) choice.offsetY) > p.height;
                    })) return false;
        }
        if (preview != null && (preview.model == null
                || !preview.model.matches("[a-z0-9_.-]+:[a-z0-9_./-]+")
                || preview.scale < 1 || preview.scale > 128
                || !fits(preview.x, preview.y, preview.width, preview.height, width, height))) return false;
        if (vitals != null) {
            if (preview == null || vitals.size() > 2) return false;
            for (var vital : vitals) {
                if (!Set.of("health", "armor").contains(vital.kind)
                        || !fits(vital.x, vital.y, 74, 9, width, height)
                        || !fits(vital.iconU, vital.iconV, 9, 9, textureWidth, textureHeight)
                        || !fits(vital.barU, vital.barV, 62, 8, textureWidth, textureHeight)
                        || !fits(vital.fillU, vital.fillV, 44, 2, textureWidth, textureHeight)
                        || !fits(vital.valueX, vital.y, 1, 9, width, height)) return false;
            }
        }
        return true;
    }

    private static boolean texturePath(String path) {
        return path != null && path.matches("textures/([a-z0-9_.-]+/)*[a-z0-9_.-]+[.]png") && !path.contains("..");
    }

    private static boolean identifier(String value) {
        return value != null && value.length() <= 256 && value.matches("[a-z0-9_.-]+:[a-z0-9_./-]+");
    }

    private static boolean key(String key) {
        return key == null || key.matches("[a-z0-9_.-]{1,64}");
    }

    private static boolean fits(int x, int y, int w, int h, int maxW, int maxH) {
        return x >= 0 && y >= 0 && w > 0 && h > 0 && w <= maxW && h <= maxH
                && x <= maxW - w && y <= maxH - h;
    }
}
