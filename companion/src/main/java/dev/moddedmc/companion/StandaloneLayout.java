package dev.moddedmc.companion;

import com.google.gson.Gson;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.resources.Identifier;

/** Generic standalone layout; all geometry and fields are declared by the pack. */
record StandaloneLayout(int version, String title, int width, int height, String texture,
                        int textureWidth, int textureHeight, int color, Map<String, Atlas> atlases,
                        List<Tab> tabs, List<Rows> lists, List<Label> labels, List<Layer> layers,
                        List<Control> controls, Input input, Pages pages, String refreshAction, int refreshInterval,
                        List<RigPreview> previews, int backgroundY, int backgroundV,
                        int backgroundHeight, boolean bottomAligned, Dialogue dialogue,
                        int backgroundU, int backgroundWidth, Form form, boolean rangeBoard, String rangeSound,
                        Plot plot, List<ItemGrid> itemGrids) {
    record ItemGrid(String source, String tab, int x, int y, int columns, int rows,
                    boolean wheelAdjust, GridSearch search) {
        int gridWidth() { return columns * StandaloneItemGrid.CELL; }
        int gridHeight() { return rows * StandaloneItemGrid.CELL; }
        int totalWidth() { return gridWidth() + StandaloneItemGrid.SCROLL_WIDTH; }
    }
    record GridSearch(int x, int y, int width, int height) {}
    List<ItemGrid> grids() { return itemGrids == null ? List.of() : itemGrids; }

    record Plot(String field, int x, int y, int width, int height, String terrainField, boolean explored) {
        Plot(String field, int x, int y, int width, int height, String terrainField) {
            this(field, x, y, width, height, terrainField, false);
        }
    }
    record Dialogue(String field, int delayMs, int intervalMs, int slideMs, String voice,
                    int voiceIntervalMs, String speakerField, int cameraMs, Arrow arrow) {}
    record Arrow(int x, int y, int u, int v, int width, int height, int delayMs, int fadeMs,
                 int ellipsisDelayMs, int ellipsisFadeMs) {}
    record Atlas(String texture, int width, int height, int u, int v, int textureWidth, int textureHeight) {
        int sourceWidth() { return textureWidth == 0 ? width : textureWidth; }
        int sourceHeight() { return textureHeight == 0 ? height : textureHeight; }
    }
    record Tab(String key, String active, String inactive, int x, int y, int width, int height) {}
    record Rows(String source, String tab, int x, int y, int width, int count, int spacing,
                String field, boolean select, String empty, String actionField,
                String inputActionField, String closeField, String copyField) {}
    record Label(String tab, String field, boolean selected, int x, int y, int width, int lines, boolean center) {}
    record Layer(String tab, String atlas, int x, int y, boolean selected, String field, String equals,
                 List<String> frames, int frameTicks) {}
    record RigPreview(String tab, String field, int x, int y, int width, int height) {}
    record Control(String tab, String atlas, int x, int y, String label, String action,
                   boolean selected, boolean input, String confirm) {}
    record Input(String tab, int x, int y, int width, int height, int maxLength, String visibleWhen) {}
    record Form(String action, List<Field> fields, Choice choice, List<Choice> choices,
                List<FormIcon> icons, boolean applyOnClose) {
        Form {
            // Existing single-choice layouts retain their previous schema and behavior.
            if (choice != null) {
                if (choices != null) throw new IllegalArgumentException("Two choice formats");
                choices = List.of(choice);
            }
        }
    }
    record Field(String name, String label, int x, int y, int width, int height, int maxLength, boolean center) {}
    record Choice(String name, String label, int x, int y, int width, int height, List<String> options) {}
    record FormIcon(String model, int x, int y, int size) {}
    record Pages(String tab, String field, int x, int y, int width, int lines, int spacing, int navX, int navY,
                 String sections, int sectionX, int sectionY, int sectionWidth, String itemField) {}

    static StandaloneLayout parse(String json, String id) {
        try {
            var entry = JsonParser.parseString(json).getAsJsonObject().get(id);
            var layout = new Gson().fromJson(entry, StandaloneLayout.class);
            return layout != null && layout.valid() ? layout : null;
        } catch (RuntimeException ignored) { return null; }
    }

    static StandaloneLayout load(Minecraft client, Identifier id) {
        var manager = client.getResourceManager();
        var catalog = manager.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), "moddedmc/screens.json"));
        if (catalog.isEmpty()) return null;
        try (var stream = catalog.get().open()) {
            var bytes = stream.readNBytes(256 * 1024 + 1);
            if (bytes.length > 256 * 1024) return null;
            var layout = parse(new String(bytes, StandardCharsets.UTF_8), id.getPath());
            if (layout == null || layout.texture != null
                    && manager.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), layout.texture)).isEmpty()) return null;
            for (var atlas : layout.atlases.values()) {
                if (manager.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), atlas.texture)).isEmpty()) return null;
            }
            return layout;
        } catch (Exception ignored) { return null; }
    }

    private boolean valid() {
        if (version != 2 || title == null || width < 1 || width > 512 || height < 1 || height > 512
                || texture == null && (plot == null || backgroundHeight != 0 || backgroundY != 0 || backgroundV != 0
                    || backgroundU != 0 || backgroundWidth != 0)
                || texture != null && (!texture(texture) || textureWidth < cropWidth() || textureHeight < height
                    || textureWidth > 4096 || textureHeight > 4096)
                || atlases == null || atlases.size() > 64 || tabs == null || tabs.size() > 16
                || lists == null || lists.size() > 16 || labels == null || labels.size() > 64
                || layers == null || layers.size() > 64 || controls == null || controls.size() > 64) return false;
        if (backgroundHeight < 0 || backgroundY < 0 || backgroundV < 0 || backgroundU < 0
                || backgroundWidth < 0 || backgroundWidth > width || backgroundU > textureWidth - cropWidth()
                || backgroundHeight > 0 && (backgroundHeight > height || backgroundY > height - backgroundHeight
                || backgroundHeight > textureHeight || backgroundV > textureHeight - backgroundHeight)) return false;
        if (dialogue != null && (!bottomAligned || !key(dialogue.field)
                || dialogue.delayMs < 0 || dialogue.delayMs > 2000
                || dialogue.intervalMs < 1 || dialogue.intervalMs > 500
                || dialogue.slideMs < 1 || dialogue.slideMs > 2000
                || dialogue.voice != null && (Identifier.tryParse(dialogue.voice) == null
                || dialogue.voiceIntervalMs < 20 || dialogue.voiceIntervalMs > 2000)
                || !optionalKey(dialogue.speakerField)
                || dialogue.cameraMs < 1 || dialogue.cameraMs > 2000)) return false;
        if (dialogue != null && dialogue.arrow != null) {
            var a = dialogue.arrow;
            if (!fits(a.x, a.y, a.width, a.height) || a.u < 0 || a.v < 0
                    || a.u > textureWidth - a.width || a.v > textureHeight - a.height
                    || a.delayMs < 0 || a.delayMs > 5000 || a.fadeMs < 1 || a.fadeMs > 5000
                    || a.ellipsisDelayMs < 0 || a.ellipsisDelayMs > 5000
                    || a.ellipsisFadeMs < 1 || a.ellipsisFadeMs > 5000) return false;
        }
        for (var atlas : atlases.values()) if (!texture(atlas.texture) || atlas.width < 1 || atlas.width > 512 || atlas.height < 1 || atlas.height > 512
                || atlas.sourceWidth() < atlas.width || atlas.sourceWidth() > 4096
                || atlas.sourceHeight() < atlas.height || atlas.sourceHeight() > 4096 || atlas.u < 0 || atlas.v < 0
                || atlas.u > atlas.sourceWidth() - atlas.width || atlas.v > atlas.sourceHeight() - atlas.height) return false;
        if (rangeSound != null && (!rangeBoard || Identifier.tryParse(rangeSound) == null)) return false;
        if (rangeBoard && (form != null || input != null || dialogue != null || pages != null
                || !tabs.isEmpty() || !labels.isEmpty() || !layers.isEmpty() || !controls.isEmpty()
                || !atlases.keySet().containsAll(List.of("outer", "bar_bg", "bar", "milestone", "label",
                    "frame_tl", "frame_tr", "frame_bl", "frame_br", "frame_left", "frame_right",
                    "frame_top", "frame_bottom", "cursor_left", "cursor", "cursor_right")))) return false;
        if (plot != null && (!key(plot.field) || !fits(plot.x, plot.y, plot.width, plot.height)
                || plot.width < 16 || plot.height < 16)) return false;
        if (!validGrids()) return false;
        var keys = new java.util.HashSet<String>();
        for (var tab : tabs) if (!key(tab.key) || !keys.add(tab.key) || !atlases.containsKey(tab.active) || !atlases.containsKey(tab.inactive)
                || !fits(tab.x, tab.y, tab.width, tab.height) || !atlasFits(tab.active, tab.x, tab.y) || !atlasFits(tab.inactive, tab.x, tab.y)) return false;
        for (var rows : lists) if (!key(rows.source) || !optionalKey(rows.field) || !tab(rows.tab)
                || !optionalKey(rows.actionField) || !optionalKey(rows.inputActionField) || !optionalKey(rows.closeField)
                || !optionalKey(rows.copyField) || rows.copyField != null && (rows.actionField != null || rows.select)
                || rows.actionField != null && rows.select || rows.inputActionField != null && (input == null || rows.actionField == null)
                || rows.count < 1 || rows.count > 64 || rows.spacing < 1 || rows.spacing > 64 || !fits(rows.x, rows.y, rows.width, rows.count * rows.spacing)) return false;
        for (var label : labels) if (!key(label.field) || !tab(label.tab) || label.lines < 1 || label.lines > 32 || !fits(label.x, label.y, label.width, label.lines * 9)) return false;
        for (var layer : layers) {
            if (!tab(layer.tab) || !atlasFits(layer.atlas, layer.x, layer.y) || !optionalKey(layer.field)) return false;
            if (layer.frames != null) {
                if (layer.frames.isEmpty() || layer.frames.size() > 16 || layer.frameTicks < 1 || layer.frameTicks > 1200) return false;
                for (String frame : layer.frames) if (!atlasFits(frame, layer.x, layer.y)) return false;
            }
        }
        if (previews != null) {
            if (previews.size() > 8) return false;
            for (var preview : previews) if (!tab(preview.tab) || !key(preview.field)
                    || !fits(preview.x, preview.y, preview.width, preview.height)) return false;
        }
        for (var control : controls) if (!tab(control.tab) || !atlasFits(control.atlas, control.x, control.y) || !key(control.action)
                || control.label == null || control.input && input == null) return false;
        if (input != null && (!tab(input.tab) || !optionalKey(input.visibleWhen) || input.maxLength < 1 || input.maxLength > (dialogue == null && plot == null ? 64 : 128) || !fits(input.x, input.y, input.width, input.height))) return false;
        if (form != null) {
            if (dialogue != null || input != null || !tabs.isEmpty() || !key(form.action) || form.fields == null
                    || form.fields.isEmpty() || form.fields.size() > 4 || form.choices == null
                    || form.choices.isEmpty() || form.choices.size() > 4
                    || controls.stream().noneMatch(control -> form.action.equals(control.action) && !control.selected)) return false;
            for (var choice : form.choices) if (!key(choice.name) || !keys.add(choice.name) || choice.label == null
                    || !fits(choice.x, choice.y, choice.width, choice.height)
                    || choice.options == null || choice.options.isEmpty() || choice.options.size() > 16
                    || choice.options.stream().anyMatch(option -> option == null || option.length() > 40)) return false;
            for (var field : form.fields) if (!key(field.name) || !keys.add(field.name) || field.label == null
                    || field.maxLength < 1 || field.maxLength > 64 || !fits(field.x, field.y, field.width, field.height)) return false;
            if (form.icons != null) {
                if (form.icons.size() > 4) return false;
                for (var icon : form.icons) if (icon.model == null || Identifier.tryParse(icon.model) == null
                        || icon.size < 1 || icon.size > 64 || !fits(icon.x, icon.y, icon.size, icon.size)) return false;
            }
        }
        if (refreshAction != null && (!key(refreshAction) || refreshInterval < 10 || refreshInterval > 1200)) return false;
        return pages == null || tab(pages.tab) && key(pages.field) && pages.lines > 0 && pages.lines <= 32 && pages.spacing > 0 && pages.spacing <= 32
                && fits(pages.x, pages.y, pages.width, pages.lines * pages.spacing) && fits(pages.navX - 25, pages.navY, 50, 10)
                && optionalKey(pages.itemField)
                && (pages.sections == null || key(pages.sections) && fits(pages.sectionX, pages.sectionY, pages.sectionWidth, 30));
    }
    private record GridRegion(String tab, int x, int y, int width, int height) {
        boolean overlaps(GridRegion other) {
            return (tab == null || other.tab == null || tab.equals(other.tab))
                    && x < (long) other.x + other.width && other.x < (long) x + width
                    && y < (long) other.y + other.height && other.y < (long) y + height;
        }
    }

    private boolean validGrids() {
        if (grids().isEmpty()) return true;
        if (grids().size() > 4 || dialogue != null || rangeBoard || plot != null || form != null || pages != null) return false;
        var sources = new java.util.HashSet<String>();
        var regions = new java.util.ArrayList<GridRegion>();
        for (var grid : grids()) {
            if (grid == null || !key(grid.source) || !sources.add(grid.source) || !tab(grid.tab)
                    || grid.columns < 1 || grid.columns > 28 || grid.rows < 1 || grid.rows > 28
                    || grid.columns * grid.rows > 256
                    || !fits(grid.x, grid.y, grid.totalWidth(), grid.gridHeight())) return false;
            var region = new GridRegion(grid.tab, grid.x, grid.y, grid.totalWidth(), grid.gridHeight());
            if (regions.stream().anyMatch(region::overlaps)) return false;
            regions.add(region);
            if (grid.search != null) {
                var field = grid.search;
                if (field.width < 16 || field.height < 9 || !fits(field.x, field.y, field.width, field.height)) return false;
                var search = new GridRegion(grid.tab, field.x, field.y, field.width, field.height);
                if (regions.stream().anyMatch(search::overlaps)) return false;
                regions.add(search);
            }
        }
        // Do not intercept legacy interactive regions, even on a pack-defined mixed layout.
        for (var region : regions) {
            for (var t : tabs) if (region.overlaps(new GridRegion(null, t.x, t.y, t.width, t.height))) return false;
            for (var list : lists) if (region.overlaps(new GridRegion(list.tab, list.x, list.y, list.width,
                    list.count * list.spacing))) return false;
            for (var control : controls) {
                var a = atlases.get(control.atlas);
                if (a != null && region.overlaps(new GridRegion(control.tab, control.x, control.y,
                        a.width, a.height))) return false;
            }
            if (input != null && region.overlaps(new GridRegion(input.tab, input.x, input.y, input.width, input.height))) return false;
        }
        return true;
    }

    private boolean tab(String key) { return key == null || tabs.stream().anyMatch(t -> t.key.equals(key)); }
    int cropWidth() { return backgroundWidth == 0 ? width : backgroundWidth; }
    private boolean atlasFits(String name, int x, int y) {
        var a = atlases.get(name);
        return a != null && fits(x, y, a.width, a.height);
    }
    private boolean fits(int x, int y, int w, int h) { return x >= 0 && y >= 0 && w > 0 && h > 0 && x <= width - w && y <= height - h; }
    private static boolean texture(String value) { return value != null && !value.contains("..") && value.matches("textures/([a-z0-9_.-]+/)*[a-z0-9_.-]+[.]png"); }
    private static boolean key(String value) { return value != null && value.matches("[a-z0-9_.-]{1,64}"); }
    private static boolean optionalKey(String value) { return value == null || key(value); }
}
