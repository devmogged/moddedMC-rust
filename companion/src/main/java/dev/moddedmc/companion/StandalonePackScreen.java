package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import dev.moddedmc.companion.rig.DisplayRigs;
import dev.moddedmc.companion.rig.GuiRigState;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.screens.ConfirmScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.chat.Style;
import net.minecraft.locale.Language;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.util.Mth;
import net.minecraft.util.FormattedCharSequence;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import com.mojang.blaze3d.platform.InputConstants;

/** Pack-defined book/dialog with local selection, tabs, scrolling and server-bound controls. */
final class StandalonePackScreen extends Screen {
    private final Identifier id;
    private final StandaloneLayout layout;
    private final HashMap<String, Integer> offsets = new HashMap<>();
    private String token, tab, selected = "";
    private JsonObject state;
    private Set<String> gridActions;
    private List<PlotPoint> plotPoints = List.of();
    private PlotTerrain terrain;
    private PlotTerrain serverTerrain;
    private String plottedRoute = "";
    private boolean panning;
    private double panX, panZ;
    private int left, top, page, ticks;
    private boolean waiting;
    private EditBox input;
    private Button nameConfirm;
    private final HashMap<String, EditBox> formInputs = new HashMap<>();
    private final HashMap<String, ItemStack> formIcons = new HashMap<>();
    private final HashMap<String, Integer> formChoices = new HashMap<>();
    private int choiceScroll;
    private int keyboardRow;
    private int animationTicks;
    private final long openedAt = now();
    private long textAt, lastBlipAt, cameraAt;
    private long choicesAt = -1;
    private int lastBlip;
    private boolean skipped, cameraStarted;
    private float startYaw, startPitch, targetYaw, targetPitch;
    private final HashMap<StandaloneLayout.RigPreview, DisplayRigs.Preview> previews = new HashMap<>();
    private final HashMap<Identifier, ItemStack> catalogItems = new HashMap<>();
    private byte[] catalogBytes;
    private final HashMap<String, GridView> itemGrids = new HashMap<>();
    private final HashMap<String, EditBox> gridSearch = new HashMap<>();

    StandalonePackScreen(Identifier id, StandaloneLayout layout, String token, JsonObject state,
                         Set<String> gridActions) {
        super(Component.literal(layout.title()));
        this.id = id;
        this.layout = layout;
        this.tab = layout.tabs().isEmpty() ? "" : layout.tabs().getFirst().key();
        update(token, state, gridActions);
    }

    boolean matches(Identifier other) { return id.equals(other); }
    boolean hasToken(String other) { return token.equals(other); }
    void update(String token, JsonObject state, Set<String> gridActions) {
        this.token = token;
        this.state = state;
        this.gridActions = gridActions;
        if (layout.plot() != null) {
            var plot = layout.plot();
            serverTerrain = plot.terrainField() == null ? null : PlotTerrain.parse(state.get(plot.terrainField()));
            String route = string(state, "name");
            if (!plot.explored() || terrain == null || !plottedRoute.equals(route) || !ExploredTerrain.available())
                terrain = serverTerrain;
            plottedRoute = route;
            refreshPlot();
        }
        waiting = false;
        ticks = 0;
        textAt = now();
        choicesAt = -1;
        choiceScroll = 0;
        keyboardRow = 0;
        skipped = false;
        lastBlip = 0;
        lastBlipAt = 0;
        for (var list : layout.lists()) if (list.actionField() != null) offsets.remove(list.source());
        inputVisibility();
        if (selected.isEmpty()) selected = string(state, "selected");
        if (selectedEntry() == null) { selected = ""; page = 0; }
        var form = layout.form();
        formChoices.clear();
        if (form != null) for (var choice : form.choices()) {
            formChoices.put(choice.name(),
                    Math.clamp(number(state, choice.name(), 0), 0, choice.options().size() - 1));
        }
        if (minecraft != null) rebuildItemGrids();
    }

    @Override protected void init() {
        left = Math.max(0, (width - layout.width()) / 2);
        top = panelTop();
        var definition = layout.input();
        if (definition != null) {
            String value = input == null ? "" : input.getValue();
            int inputWidth = layout.dialogue() == null ? definition.width() : Math.min(180, Math.max(120, width - 104));
            int inputX = layout.dialogue() == null ? left + definition.x() : (width - inputWidth - 70) / 2;
            int inputY = layout.dialogue() == null ? top + definition.y() : nameInputY();
            input = addRenderableWidget(new EditBox(font, inputX, inputY,
                    inputWidth, layout.dialogue() == null ? definition.height() : 20, Component.literal("Input")));
            input.setMaxLength(definition.maxLength());
            input.setBordered(definition.visibleWhen() != null);
            input.setTextShadow(false);
            input.setTextColor(layout.color());
            input.setTextColorUneditable(layout.color());
            input.setValue(value);
            if (layout.dialogue() != null)
                nameConfirm = addRenderableWidget(Button.builder(Component.literal("Confirm"), button -> submitName())
                        .bounds(inputX + inputWidth + 6, inputY, 64, 20).build());
            inputVisibility();
            if ("true".equals(string(state, "keyboard_rows"))) setInitialFocus(input);
        }
        var form = layout.form();
        if (form != null) {
            for (var field : form.fields()) {
                var previous = formInputs.get(field.name());
                String value = previous == null ? string(state, field.name()) : previous.getValue();
                var box = addRenderableWidget(new EditBox(font, left + field.x(), top + field.y(),
                        field.width(), field.height(), Component.literal(field.label())));
                box.setMaxLength(field.maxLength());
                box.setBordered(false);
                box.setCentered(field.center());
                box.setTextShadow(false);
                box.setTextColor(0xffffffff);
                box.setTooltip(Tooltip.create(Component.literal(field.label())));
                box.setValue(value);
                formInputs.put(field.name(), box);
            }
            var first = formInputs.get(form.fields().getFirst().name());
            setInitialFocus(first);
            first.setHighlightPos(0);
            formIcons.clear();
            if (form.icons() != null) for (var icon : form.icons()) {
                var model = Identifier.parse(icon.model());
                var definitionFile = Identifier.fromNamespaceAndPath(model.getNamespace(), "items/" + model.getPath() + ".json");
                if (minecraft.getResourceManager().getResource(definitionFile).isEmpty()) continue;
                var stack = new ItemStack(Items.PAPER);
                stack.set(DataComponents.ITEM_MODEL, model);
                formIcons.put(icon.model(), stack);
            }
        }
        initItemGrids();
    }

    private record GridItem(StandaloneItemGrid.Row row, ItemStack stack, String name) {}
    private static final class GridView {
        final List<GridItem> all;
        List<GridItem> filtered;
        String query;
        int offset;

        GridView(List<GridItem> all, String query, int offset, StandaloneLayout.ItemGrid grid) {
            this.all = all;
            this.offset = offset;
            filter(query, grid, false);
        }

        void filter(String next, StandaloneLayout.ItemGrid grid, boolean reset) {
            if (!next.equals(query)) {
                query = next;
                filtered = all.stream().filter(item -> StandaloneItemGrid.matches(item.row, item.name, next)).toList();
                if (reset) offset = 0;
            }
            offset = Math.clamp(offset, 0, StandaloneItemGrid.maxOffset(filtered.size(), grid.columns(), grid.rows()));
        }
    }

    private void initItemGrids() {
        for (var grid : layout.grids()) {
            var field = grid.search();
            if (field == null) continue;
            var previous = gridSearch.get(grid.source());
            var box = addRenderableWidget(new EditBox(font, left + field.x(), top + field.y(),
                    field.width(), field.height(), Component.translatable("gui.recipebook.search_hint")));
            box.setMaxLength(64);
            box.setHint(Component.translatable("gui.recipebook.search_hint"));
            if (previous != null) box.setValue(previous.getValue());
            gridSearch.put(grid.source(), box);
        }
        rebuildItemGrids();
    }

    private String gridQuery(StandaloneLayout.ItemGrid grid) {
        var box = gridSearch.get(grid.source());
        return box == null ? "" : box.getValue();
    }

    private void rebuildItemGrids() {
        if (layout.grids().isEmpty()) return;
        var level = Minecraft.getInstance().level;
        var replacements = new HashMap<String, GridView>();
        var actions = new HashSet<String>();
        boolean valid = level != null && gridActions != null;
        if (valid) for (var grid : layout.grids()) {
            var rows = StandaloneItemGrid.parse(state.get(grid.source()));
            if (rows == null) { valid = false; break; }
            var items = new ArrayList<GridItem>();
            for (var row : rows) {
                var stack = row.display(level);
                if (stack.isEmpty() || !StandaloneItemGrid.admitAction(row, gridActions, actions)) {
                    valid = false;
                    break;
                }
                items.add(new GridItem(row, stack, stack.getHoverName().getString()));
            }
            if (!valid) break;
            var old = itemGrids.get(grid.source());
            replacements.put(grid.source(), new GridView(List.copyOf(items), gridQuery(grid),
                    old == null ? 0 : old.offset, grid));
        }
        itemGrids.clear();
        if (valid) itemGrids.putAll(replacements);
        gridVisibility();
    }

    private void gridVisibility() {
        for (var grid : layout.grids()) {
            var box = gridSearch.get(grid.source());
            if (box == null) continue;
            boolean show = visible(grid.tab()) && itemGrids.containsKey(grid.source());
            box.setVisible(show);
            box.setEditable(show);
            if (!show) box.setFocused(false);
        }
    }

    private GridView gridView(StandaloneLayout.ItemGrid grid) {
        var view = itemGrids.get(grid.source());
        if (view != null) view.filter(gridQuery(grid), grid, true);
        return view;
    }

    private void extractItemGrids(GuiGraphicsExtractor graphics, int mx, int my) {
        for (var grid : layout.grids()) {
            if (!visible(grid.tab())) continue;
            var view = gridView(grid);
            if (view == null) continue;
            int first = view.offset * grid.columns();
            int hover = StandaloneItemGrid.indexAt(mx - left - grid.x(), my - top - grid.y(),
                    grid.columns(), grid.rows(), view.offset);
            int cell = StandaloneItemGrid.CELL;
            for (int i = 0; i < grid.columns() * grid.rows(); i++) {
                int x = left + grid.x() + i % grid.columns() * cell;
                int y = top + grid.y() + i / grid.columns() * cell;
                graphics.fill(x, y, x + 16, y + 16, 0xff555555);
                if (first + i == hover) graphics.fill(x, y, x + 16, y + 16, 0x80ffffff);
                if (first + i >= view.filtered.size()) continue;
                var item = view.filtered.get(first + i);
                graphics.item(item.stack, x, y);
                if (item.row.count() != 1) {
                    String count = Long.toString(item.row.count());
                    float scale = Math.min(0.85F, 16F / Math.max(1, font.width(count)));
                    var pose = graphics.pose();
                    pose.pushMatrix();
                    try {
                        pose.translate(x + 17 - scale * font.width(count), y + 16 - scale * 9);
                        pose.scale(scale, scale);
                        graphics.text(font, count, 0, 0, 0xffffffff, true);
                    } finally { pose.popMatrix(); }
                }
            }
            int sx = left + grid.x() + grid.gridWidth();
            int sy = top + grid.y();
            int track = grid.gridHeight();
            int max = StandaloneItemGrid.maxOffset(view.filtered.size(), grid.columns(), grid.rows());
            int thumb = max == 0 ? track : Math.max(8, track * grid.rows() / (max + grid.rows()));
            int slide = max == 0 ? 0 : (track - thumb) * view.offset / max;
            graphics.fill(sx, sy, sx + StandaloneItemGrid.SCROLL_WIDTH, sy + track, 0xff333333);
            graphics.fill(sx + 1, sy + slide, sx + StandaloneItemGrid.SCROLL_WIDTH - 1, sy + slide + thumb, 0xff999999);
            if (hover >= first && hover >= 0 && hover < view.filtered.size())
                graphics.setTooltipForNextFrame(font, view.filtered.get(hover).stack, mx, my);
        }
    }

    private void sendGrid(GridItem item, String gesture) {
        if (waiting || gesture == null || item.row.action() == null) return;
        waiting = true;
        PackScreens.click(token, item.row.action(), gesture);
    }

    private boolean gridClicked(MouseButtonEvent event) {
        double x = event.x() - left, y = event.y() - top;
        for (var grid : layout.grids()) {
            if (!visible(grid.tab()) || !hit(x, y, grid.x(), grid.y(), grid.totalWidth(), grid.gridHeight())) continue;
            var view = gridView(grid);
            if (view == null) return true;
            if (x >= grid.x() + grid.gridWidth()) {
                if (event.button() == InputConstants.MOUSE_BUTTON_LEFT) {
                    int max = StandaloneItemGrid.maxOffset(view.filtered.size(), grid.columns(), grid.rows());
                    view.offset = Math.clamp((int)Math.round((y - grid.y()) / Math.max(1, grid.gridHeight() - 1) * max), 0, max);
                }
                return true;
            }
            int index = StandaloneItemGrid.indexAt(x - grid.x(), y - grid.y(), grid.columns(), grid.rows(), view.offset);
            if (index >= 0 && index < view.filtered.size())
                sendGrid(view.filtered.get(index), StandaloneItemGrid.clickGesture(event.button(), event.hasShiftDown()));
            return true;
        }
        return false;
    }

    private boolean gridScrolled(double mx, double my, double vertical) {
        if (!Double.isFinite(vertical) || vertical == 0) return false;
        double x = mx - left, y = my - top;
        for (var grid : layout.grids()) {
            if (!visible(grid.tab()) || !hit(x, y, grid.x(), grid.y(), grid.totalWidth(), grid.gridHeight())) continue;
            var view = gridView(grid);
            if (view == null) return true;
            int index = StandaloneItemGrid.indexAt(x - grid.x(), y - grid.y(), grid.columns(), grid.rows(), view.offset);
            if (grid.wheelAdjust() && index >= 0 && index < view.filtered.size()
                    && view.filtered.get(index).row.action() != null) {
                sendGrid(view.filtered.get(index), StandaloneItemGrid.wheelGesture(vertical, minecraft.hasShiftDown()));
            } else {
                int max = StandaloneItemGrid.maxOffset(view.filtered.size(), grid.columns(), grid.rows());
                view.offset = Math.clamp(view.offset + (vertical < 0 ? 1 : -1), 0, max);
            }
            return true;
        }
        return false;
    }

    private void submitForm() {
        var form = layout.form();
        String action = string(state, form.action());
        if (waiting || action.isEmpty()) return;
        var values = new JsonObject();
        for (var field : form.fields()) values.addProperty(field.name(), formInputs.get(field.name()).getValue());
        for (var choice : form.choices()) values.addProperty(choice.name(), formChoices.get(choice.name()));
        waiting = true;
        PackScreens.click(token, action, values.toString());
        minecraft.gui.setScreen(null);
    }

    private void inputVisibility() {
        if (input == null) return;
        boolean visible = dialogueComplete() && visible(layout.input().tab()) && (layout.input().visibleWhen() == null
                || "true".equals(string(state, layout.input().visibleWhen())));
        input.setVisible(visible);
        input.setEditable(visible);
        if (nameConfirm != null) {
            nameConfirm.setVisible(visible);
            nameConfirm.active = visible && !waiting && input.getValue().codePoints().filter(cp -> !Character.isWhitespace(cp)).count() <= 50;
        }
        if (!visible) input.setFocused(false);
    }

    @Override public boolean isPauseScreen() { return false; }
    @Override public void onClose() {
        if (layout.form() != null && layout.form().applyOnClose() && !waiting
                && !string(state, layout.form().action()).isEmpty()) {
            submitForm();
            return;
        }
        PackScreens.close(token);
        super.onClose();
    }
    @Override public void tick() {
        animationTicks++;
        if (animationTicks % 20 == 0 && layout.plot() != null && layout.plot().explored()) refreshPlot();
        inputVisibility();
        gridVisibility();
        if (waiting || layout.refreshAction() == null || ++ticks < layout.refreshInterval()) return;
        String action = string(state, layout.refreshAction());
        if (!action.isEmpty()) {
            waiting = true;
            PackScreens.click(token, action, "");
        }
    }
    private boolean visible(String key) { return key == null || tab.equals(key); }
    private static String string(JsonElement object, String field) {
        if (object == null || field == null || !object.isJsonObject()) return "";
        var value = object.getAsJsonObject().get(field);
        return value != null && value.isJsonPrimitive() ? value.getAsString() : "";
    }
    private static int number(JsonElement object, String field, int fallback) {
        try { return Integer.parseInt(string(object, field)); }
        catch (NumberFormatException ignored) { return fallback; }
    }

    private static long now() { return System.nanoTime() / 1_000_000L; }

    private String dialogueText() {
        return dialogueComponent().getString();
    }

    private Component dialogueComponent() {
        if (layout.dialogue() == null) return Component.literal("");
        var localized = state.get(layout.dialogue().field() + "_localized");
        if (localized != null && localized.isJsonArray()) {
            var result = Component.literal("");
            boolean first = true;
            for (var line : localized.getAsJsonArray()) {
                if (!first) result.append("\n");
                result.append(localizedComponent(line));
                first = false;
            }
            return result;
        }
        return Component.literal(string(state, layout.dialogue().field()));
    }

    private static MutableComponent localizedComponent(JsonElement entry) {
        String key = string(entry, "key"), name = string(entry, "name");
        var language = Language.getInstance();
        if (key.isEmpty() || !language.has(key)) return emphasis(Component.literal(string(entry, "fallback")), entry);
        String template = language.getOrDefault(key).replace("{name}", name);
        var args = new ArrayList<Component>();
        var values = entry.getAsJsonObject().get("args");
        if (values != null && values.isJsonArray())
            for (var value : values.getAsJsonArray()) args.add(localizedComponent(value));
        var matcher = java.util.regex.Pattern.compile("%%|%(?:(\\d+)\\$)?s").matcher(template);
        var result = Component.literal("");
        int next = 0;
        int end = 0;
        while (matcher.find()) {
            result.append(template.substring(end, matcher.start()));
            if (matcher.group().equals("%%")) result.append("%");
            else {
                int index = next;
                if (matcher.group(1) == null) next++;
                else try { index = Integer.parseInt(matcher.group(1)) - 1; }
                catch (NumberFormatException ignored) { index = -1; }
                result.append(index >= 0 && index < args.size() ? args.get(index) : Component.literal(name));
            }
            end = matcher.end();
        }
        result.append(template.substring(end));
        return emphasis(result, entry);
    }

    private static MutableComponent emphasis(MutableComponent component, JsonElement entry) {
        if (entry == null || !entry.isJsonObject()) return component;
        var italic = entry.getAsJsonObject().get("italic");
        var bold = entry.getAsJsonObject().get("bold");
        if (italic != null && italic.isJsonPrimitive() && italic.getAsJsonPrimitive().isBoolean())
            component.withStyle(style -> style.withItalic(italic.getAsBoolean()));
        if (bold != null && bold.isJsonPrimitive() && bold.getAsJsonPrimitive().isBoolean())
            component.withStyle(style -> style.withBold(bold.getAsBoolean()));
        return component;
    }

    /** Preserve each argument's emphasis while revealing Unicode code points. */
    private static Component visiblePrefix(Component full, int count) {
        var result = Component.literal("");
        int[] remaining = {count};
        full.visitWithoutResult((style, value) -> {
            int take = Math.min(remaining[0], value.codePointCount(0, value.length()));
            if (take > 0) result.append(Component.literal(DialogueAnimation.prefix(value, take)).withStyle(style));
            remaining[0] -= take;
            return java.util.Optional.empty();
        }, Style.EMPTY);
        return result;
    }

    private int visibleCount(String value) {
        var d = layout.dialogue();
        return skipped || d == null ? value.codePointCount(0, value.length())
                : DialogueAnimation.visibleCount(value, now() - textAt, d.delayMs(), d.intervalMs());
    }

    private boolean dialogueComplete() {
        if (layout.dialogue() == null || skipped) return true;
        String value = dialogueText();
        return visibleCount(value) == value.codePointCount(0, value.length());
    }

    private boolean nameInput() {
        return "true".equals(string(state, "name_input"));
    }

    private int nameInputY() {
        return Math.max(8, top + layout.backgroundY() - 30);
    }

    private void submitName() {
        for (var list : layout.lists()) if (list.inputActionField() != null)
            for (var row : rows(list.source())) if (!string(row, list.inputActionField()).isEmpty()) {
                sendRow(list, row);
                return;
            }
    }

    private record Choice(JsonElement row, List<FormattedCharSequence> lines, int height) {}
    private record Choices(int x, int width, int top, int bottom, int maxScroll, List<Choice> rows) {}

    private Choices choices(StandaloneLayout.Rows list) {
        int w = Math.max(80, Math.min(240, width - 32));
        var choices = new ArrayList<Choice>();
        int total = 0, visibleHeight = 0;
        for (var row : rows(list.source())) {
            var lines = font.split(rowComponent(row, list), w);
            int h = Math.max(16, lines.size() * 9 + 8);
            if (choices.size() < 5) visibleHeight += h + (choices.isEmpty() ? 0 : 5);
            total += h + (choices.isEmpty() ? 0 : 5);
            choices.add(new Choice(row, lines, h));
        }
        int bottom = top + layout.backgroundY() - 10;
        int viewport = Math.max(0, Math.min(visibleHeight, bottom - 8));
        int max = Math.max(0, total - viewport);
        choiceScroll = Math.clamp(choiceScroll, 0, max);
        return new Choices((width - w) / 2, w, bottom - viewport, bottom, max, choices);
    }

    private void extractChoices(GuiGraphicsExtractor graphics, StandaloneLayout.Rows list, int mx, int my) {
        if (nameInput()) return;
        var c = choices(list);
        if (c.bottom() <= c.top()) return;
        graphics.enableScissor(0, c.top(), width, c.bottom());
        try {
            int y = c.top() - choiceScroll;
            for (var choice : c.rows()) {
                boolean hover = my >= c.top() && my < c.bottom()
                        && hit(mx, my, c.x() - 4, y - 2, c.width() + 8, choice.height() + 4);
                graphics.fill(c.x() - 4, y - 2, c.x() + c.width() + 4, y + choice.height() + 2,
                        hover ? 0xaafff1e1 : 0x66fff1e1);
                for (int n = 0; n < choice.lines().size(); n++)
                    graphics.text(font, choice.lines().get(n), c.x(), y + 4 + n * 9, hover ? 0xff2a1b12 : 0xff3a2a1e, false);
                y += choice.height() + 5;
            }
        } finally { graphics.disableScissor(); }
    }

    private StandaloneLayout.Rows arrowList() {
        if (layout.dialogue() == null || layout.dialogue().arrow() == null
                || "true".equals(string(state, "name_input"))) return null;
        for (var list : layout.lists()) {
            if (list.actionField() == null) continue;
            var rows = rows(list.source());
            if (rows.size() == 1 && ("...".equals(rowText(rows.get(0), list).trim())
                    || "true".equals(string(state, "terminal")))) return list;
        }
        return null;
    }

    private long arrowDelay() {
        var arrow = layout.dialogue().arrow();
        return "...".equals(dialogueText().trim()) ? arrow.ellipsisDelayMs() : arrow.delayMs();
    }

    private boolean advanceDialogue() {
        if (layout.dialogue() == null) return false;
        if (!dialogueComplete()) {
            skipped = true;
            choicesAt = now();
            inputVisibility();
            return true;
        }
        var list = arrowList();
        if (list == null) return false;
        if (choicesAt < 0) choicesAt = now();
        if (now() - choicesAt >= arrowDelay() || "true".equals(string(state, "terminal"))) {
            sendRow(list, rows(list.source()).get(0));
        }
        return true;
    }

    private void sendRow(StandaloneLayout.Rows list, JsonElement row) {
        String action = string(row, list.actionField());
        if (id.equals(SchematicFiles.TABLE_SCREEN) && action.equals("choose_local_file")) {
            if (waiting) return;
            String name = string(row, "file");
            int max = number(state, "max_bytes", 0);
            int part = number(state, "part_bytes", 0);
            byte[] bytes = SchematicFiles.readSelected(minecraft, name, max);
            if (bytes != null && PackScreens.upload(token, name, bytes, part)) {
                waiting = true;
                state.addProperty("status", "Uploading...");
            } else {
                state.addProperty("status", "This file could not be read.");
            }
            return;
        }
        if (id.equals(SchematicFiles.QUILL_SCREEN) && "true".equals(string(row, "local_file"))) {
            if (waiting || action.isEmpty()) return;
            var region = state.get("local_bounds");
            var label = input == null ? "" : input.getValue().trim();
            boolean upload = "true".equals(string(row, "local_upload"));
            String localDone = upload ? string(row, "local_done") : action;
            String typed = upload ? string(row, list.inputActionField()) : "";
            if (localDone.isEmpty() || (upload && typed.isEmpty())) return;
            var file = SchematicFiles.saveQuill(minecraft,
                    region != null && region.isJsonArray() ? region.getAsJsonArray() : null, label);
            if (file == null) {
                if (minecraft.player != null) minecraft.player.sendSystemMessage(Component.literal("Could not save the local schematic."));
                return;
            }
            int maxBytes = Math.min(SchematicFiles.MAX_FILE,
                    Math.max(0, number(row, "local_max", SchematicFiles.MAX_FILE)));
            waiting = true;
            if (upload && file.bytes() <= maxBytes) {
                PackScreens.click(token, label.isEmpty() ? action : typed, label);
            } else {
                PackScreens.click(token, localDone, "");
            }
            minecraft.player.sendSystemMessage(Component.literal("Saved as " + file.name()));
            if (upload && file.bytes() > maxBytes) {
                minecraft.player.sendSystemMessage(Component.literal("This schematic is too large to upload."));
            }
            minecraft.gui.setScreen(null);
            return;
        }
        String typedAction = string(row, list.inputActionField());
        String value = input == null || typedAction.isEmpty() ? "" : input.getValue().trim();
        boolean freeText = "true".equals(string(row, "free_text"));
        if (waiting || action.isEmpty() || (layout.dialogue() == null && !freeText
                ? !value.matches("[A-Za-z0-9_. -]{0,64}")
                : value.length() > 128 || value.codePoints().anyMatch(Character::isISOControl)
                    || layout.dialogue() != null
                        && value.codePoints().filter(cp -> !Character.isWhitespace(cp)).count() > 50)) return;
        waiting = true;
        PackScreens.click(token, value.isEmpty() ? action : typedAction, value);
        if (input != null) input.setValue("");
        if ("true".equals(string(row, list.closeField()))) minecraft.gui.setScreen(null);
    }

    private int panelTop() {
        int target = Math.max(0, layout.bottomAligned() ? height - layout.height() - 1 : (height - layout.height()) / 2);
        var d = layout.dialogue();
        if (d == null) return target;
        float t = Math.clamp((now() - openedAt) / (float)d.slideMs(), 0, 1);
        int start = height + 8 - layout.backgroundY();
        return Math.round(Mth.lerp(DialogueAnimation.easeOut(t), start, target));
    }

    private void dialogueFrame() {
        var d = layout.dialogue();
        if (d == null) return;
        top = panelTop();
        if (input != null) input.setY(nameInputY());
        if (nameConfirm != null) nameConfirm.setY(nameInputY());
        inputVisibility();
        String value = dialogueText();
        int count = visibleCount(value);
        long time = now();
        if (dialogueComplete() && choicesAt < 0) choicesAt = time;
        if (!skipped && d.voice() != null && time - lastBlipAt >= d.voiceIntervalMs()) {
            while (lastBlip < count) {
                int index = lastBlip++;
                if (!DialogueAnimation.voiced(value.codePointAt(value.offsetByCodePoints(0, index)), index)) continue;
                float pitch = (float)java.util.concurrent.ThreadLocalRandom.current().nextDouble(.94, 1.07);
                minecraft.getSoundManager().play(SimpleSoundInstance.forUI(
                        Holder.direct(SoundEvent.createVariableRangeEvent(Identifier.parse(d.voice()))), pitch, .42f));
                lastBlipAt = time;
                break;
            }
        }
        if (minecraft.player == null || minecraft.level == null || d.speakerField() == null) return;
        if (!cameraStarted) {
            var speaker = minecraft.level.getEntity(number(state, d.speakerField(), -1));
            if (speaker == null) return;
            var offset = speaker.getEyePosition().add(0, -.25, 0).subtract(minecraft.player.getEyePosition());
            startYaw = minecraft.player.getYRot();
            startPitch = minecraft.player.getXRot();
            targetYaw = (float)Math.toDegrees(Math.atan2(offset.z, offset.x)) - 90;
            targetPitch = (float)-Math.toDegrees(Math.atan2(offset.y, Math.hypot(offset.x, offset.z)));
            cameraAt = time;
            cameraStarted = true;
        }
        if (cameraAt == 0) return;
        float t = Math.clamp((time - cameraAt) / (float)d.cameraMs(), 0, 1);
        float eased = DialogueAnimation.easeInOut(t);
        float yaw = startYaw + Mth.wrapDegrees(targetYaw - startYaw) * eased;
        minecraft.player.setYRot(yaw);
        minecraft.player.setYHeadRot(yaw);
        minecraft.player.setXRot(Mth.lerp(eased, startPitch, targetPitch));
        if (t == 1) cameraAt = 0;
    }

    private void preview(GuiGraphicsExtractor graphics, StandaloneLayout.RigPreview definition,
                         JsonElement entry, int mx, int my, float delta) {
        if (!FabricLoader.getInstance().isModLoaded("geckolib") || entry == null || !entry.isJsonObject()) return;
        var data = entry.getAsJsonObject().get(definition.field());
        var model = Identifier.tryParse(string(data, "rig"));
        int scale = number(data, "scale", 0);
        int dx = number(data, "offsetX", 0), dy = number(data, "offsetY", 0);
        if (model == null || scale < 1 || scale > 128 || Math.abs((long) dx) > definition.width()
                || Math.abs((long) dy) > definition.height()) return;
        var frame = previews.computeIfAbsent(definition, unused -> new DisplayRigs.Preview()).extract(
                model, string(data, "texture"), string(entry, "id"), delta);
        if (frame == null) return;
        int x = left + definition.x(), y = top + definition.y();
        int centerX = x + definition.width() / 2 + dx, centerY = y + definition.height() + dy;
        float yaw = (float) Math.atan((centerX - mx) / 40f);
        float pitch = (float) Math.atan((centerY - definition.height() - my) / 40f);
        var rotation = new Quaternionf().rotateZ((float) Math.PI)
                .rotateX(pitch * (float) Math.toRadians(20)).rotateY(-yaw * (float) Math.toRadians(20));
        var translation = new Vector3f(dx / (float) scale, (definition.height() / 2f + dy) / scale, 0);
        graphics.enableScissor(x, y, x + definition.width(), y + definition.height());
        try {
            graphics.entity(new GuiRigState(frame), scale, translation, rotation, new Quaternionf(),
                    x, y, x + definition.width(), y + definition.height());
        } finally { graphics.disableScissor(); }
    }

    private ItemStack icon(String value) {
        var id = Identifier.tryParse(value);
        if (id == null) return ItemStack.EMPTY;
        var bytes = Companion.creativeCatalog();
        if (bytes != catalogBytes) {
            catalogBytes = bytes;
            catalogItems.clear();
            if (bytes != null && minecraft.level != null) {
                for (var stack : CreativeCatalog.decode(bytes, minecraft.level.registryAccess())) {
                    var model = stack.get(DataComponents.ITEM_MODEL);
                    if (model != null) catalogItems.put(model, stack);
                }
            }
        }
        var custom = catalogItems.get(id);
        if (custom != null) return custom;
        var definitionFile = Identifier.fromNamespaceAndPath(id.getNamespace(), "items/" + id.getPath() + ".json");
        if (!id.getNamespace().equals("minecraft") && minecraft.getResourceManager().getResource(definitionFile).isPresent()) {
            var stack = new ItemStack(Items.PAPER);
            stack.set(DataComponents.ITEM_MODEL, id);
            return stack;
        }
        return BuiltInRegistries.ITEM.getOptional(id).map(ItemStack::new).orElse(ItemStack.EMPTY);
    }
    private JsonArray rows(String source) {
        var value = state.get(source);
        return value != null && value.isJsonArray() ? value.getAsJsonArray() : new JsonArray();
    }
    private JsonElement selectedEntry() {
        if (selected.isEmpty()) return null;
        for (var definition : layout.lists()) if (definition.select()) {
            for (var row : rows(definition.source())) if (selected.equals(string(row, "id"))) return row;
        }
        return null;
    }
    private static boolean hit(double x, double y, int rx, int ry, int w, int h) {
        return x >= rx && y >= ry && x < rx + w && y < ry + h;
    }
    private int offset(StandaloneLayout.Rows definition) {
        return Math.clamp(offsets.getOrDefault(definition.source(), 0), 0, Math.max(0, rows(definition.source()).size() - definition.count()));
    }
    private String rowText(JsonElement row, StandaloneLayout.Rows definition) {
        return rowComponent(row, definition).getString();
    }

    private Component rowComponent(JsonElement row, StandaloneLayout.Rows definition) {
        if (definition.field() != null && row.isJsonObject()) {
            var localized = row.getAsJsonObject().get(definition.field() + "_localized");
            if (localized != null && localized.isJsonObject()) return localizedComponent(localized);
        }
        return Component.literal(definition.field() == null ? (row.isJsonPrimitive() ? row.getAsString() : "") : string(row, definition.field()));
    }
    private void atlas(GuiGraphicsExtractor graphics, String name, int x, int y) {
        var a = layout.atlases().get(name);
        graphics.blit(GuiPipeline.TEXTURED, Identifier.fromNamespaceAndPath(id.getNamespace(), a.texture()),
                left + x, top + y, a.u(), a.v(), a.width(), a.height(), a.sourceWidth(), a.sourceHeight(), 0xffffffff);
    }
    private void blit(GuiGraphicsExtractor graphics, String texture, int x, int y, int w, int h, int tw, int th) {
        graphics.blit(GuiPipeline.TEXTURED, Identifier.fromNamespaceAndPath(id.getNamespace(), texture),
            left + x, top + y, 0, 0, w, h, tw, th, 0xffffffff);
    }
    private void text(GuiGraphicsExtractor graphics, String value, int x, int y, int color) {
        graphics.text(font, value, left + x, top + y, color, false);
    }
    private List<FormattedCharSequence> wrap(String value, int width) {
        var lines = new ArrayList<FormattedCharSequence>();
        for (String line : value.split("\\R", -1)) {
            if (line.isEmpty()) lines.add(FormattedCharSequence.EMPTY);
            else lines.addAll(font.split(Component.literal(line), width));
        }
        return lines;
    }
    private List<FormattedCharSequence> pageLines() {
        var p = layout.pages();
        return p == null ? List.of() : wrap(string(selectedEntry(), p.field()), p.width());
    }
    private int overviewPages(List<FormattedCharSequence> lines) {
        return Math.max(1, (lines.size() + layout.pages().lines() - 1) / layout.pages().lines());
    }
    private JsonArray sections() {
        var entry = selectedEntry();
        var p = layout.pages();
        if (entry == null || p == null || p.sections() == null) return new JsonArray();
        var value = entry.getAsJsonObject().get(p.sections());
        return value != null && value.isJsonArray() ? value.getAsJsonArray() : new JsonArray();
    }
    private int totalPages(List<FormattedCharSequence> lines) {
        return overviewPages(lines) + Math.min(2, sections().size());
    }

    @Override public void extractBackground(GuiGraphicsExtractor graphics) {
        if (!layout.bottomAligned()) super.extractBackground(graphics);
    }

    record PlotPoint(int x, int y) {}

    record PlotTerrain(int x, int z, int step, int columns, int rows, int[] colors) {
        static PlotTerrain parse(JsonElement value) {
            if (!(value instanceof JsonArray data) || data.size() != 6
                    || !(data.get(5) instanceof JsonArray palette)) return null;
            try {
                int step = data.get(2).getAsInt(), columns = data.get(3).getAsInt(), rows = data.get(4).getAsInt();
                if (step < 1 || step > 6_000_000 || columns < 1 || columns > 64
                        || rows < 1 || rows > 64 || palette.size() != columns * rows) return null;
                Integer x = plotCoordinate(data.get(0)), z = plotCoordinate(data.get(1));
                if (x == null || z == null) return null;
                int[] colors = new int[palette.size()];
                for (int i = 0; i < colors.length; i++) colors[i] = palette.get(i).getAsInt();
                return new PlotTerrain(x, z, step, columns, rows, colors);
            } catch (RuntimeException ignored) {
                return null;
            }
        }

        PlotPoint project(int worldX, int worldZ, StandaloneLayout.Plot plot) {
            return new PlotPoint((int) Math.round((worldX - x + 0.5) * plot.width() / (columns * step)),
                    (int) Math.round((worldZ - z + 0.5) * plot.height() / (rows * step)));
        }

        int worldX(double px, StandaloneLayout.Plot plot) {
            return x + (int) Math.floor(px / plot.width() * columns * step);
        }

        int worldZ(double py, StandaloneLayout.Plot plot) {
            return z + (int) Math.floor(py / plot.height() * rows * step);
        }

        String coordinates(double px, double py, StandaloneLayout.Plot plot) {
            return worldX(px, plot) + " " + worldZ(py, plot);
        }

        PlotTerrain view(long nextX, long nextZ, int nextStep) {
            int scale = Math.clamp(nextStep, 1, 59_999_998 / Math.max(columns, rows));
            int originX = (int) Math.clamp(nextX, -29_999_999L, 30_000_000L - (long) columns * scale);
            int originZ = (int) Math.clamp(nextZ, -29_999_999L, 30_000_000L - (long) rows * scale);
            return new PlotTerrain(originX, originZ, scale, columns, rows, new int[columns * rows]);
        }

        PlotTerrain zoom(double px, double py, StandaloneLayout.Plot plot, boolean inward) {
            int scale = Math.clamp(inward ? step / 2 : step * 2, 1, 59_999_998 / Math.max(columns, rows));
            double fx = px / plot.width(), fz = py / plot.height();
            return view(Math.round(x + fx * columns * (step - scale)),
                    Math.round(z + fz * rows * (step - scale)), scale);
        }
    }

    private void refreshPlot() {
        var plot = layout.plot();
        if (plot == null) return;
        if (plot.explored() && terrain != null && ExploredTerrain.available()) {
            var t = terrain;
            int[] colors = ExploredTerrain.colors(t.x(), t.z(), t.step(), t.columns(), t.rows());
            if (serverTerrain != null && t.x() == serverTerrain.x() && t.z() == serverTerrain.z()
                    && t.step() == serverTerrain.step() && t.columns() == serverTerrain.columns()
                    && t.rows() == serverTerrain.rows()) {
                for (int i = 0; i < colors.length; i++) {
                    if (serverTerrain.colors()[i] != 0) colors[i] = serverTerrain.colors()[i];
                }
            }
            terrain = new PlotTerrain(t.x(), t.z(), t.step(), t.columns(), t.rows(), colors);
        }
        plotPoints = projectPlot(state.get(plot.field()), plot, terrain);
    }

    static List<PlotPoint> projectPlot(JsonElement value, StandaloneLayout.Plot plot) {
        return projectPlot(value, plot, null);
    }

    static List<PlotPoint> projectPlot(JsonElement value, StandaloneLayout.Plot plot, PlotTerrain terrain) {
        if (!(value instanceof JsonArray points) || points.isEmpty() || points.size() > 512) return List.of();
        var source = new ArrayList<PlotPoint>(points.size());
        int minX = Integer.MAX_VALUE, minY = Integer.MAX_VALUE;
        int maxX = Integer.MIN_VALUE, maxY = Integer.MIN_VALUE;
        for (var element : points) {
            if (!(element instanceof JsonArray pair) || pair.size() != 2) return List.of();
            Integer x = plotCoordinate(pair.get(0)), y = plotCoordinate(pair.get(1));
            if (x == null || y == null) return List.of();
            source.add(terrain == null ? new PlotPoint(x, y) : terrain.project(x, y, plot));
            minX = Math.min(minX, x);
            maxX = Math.max(maxX, x);
            minY = Math.min(minY, y);
            maxY = Math.max(maxY, y);
        }
        if (terrain != null) return source;
        double scale = Math.min((plot.width() - 12.0) / Math.max(1, maxX - minX),
                (plot.height() - 12.0) / Math.max(1, maxY - minY));
        double centerX = (minX + maxX) * 0.5, centerY = (minY + maxY) * 0.5;
        var projected = new ArrayList<PlotPoint>(source.size());
        for (var point : source) {
            projected.add(new PlotPoint(plot.width() / 2 + (int) Math.round((point.x() - centerX) * scale),
                    plot.height() / 2 + (int) Math.round((point.y() - centerY) * scale)));
        }
        return projected;
    }

    private static Integer plotCoordinate(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) return null;
        try {
            double coordinate = value.getAsDouble();
            if (!Double.isFinite(coordinate) || Math.abs(coordinate) >= 30_000_000
                    || coordinate != Math.rint(coordinate)) return null;
            return (int) coordinate;
        } catch (NumberFormatException ignored) {
            return null;
        }
    }

    private void extractPlot(GuiGraphicsExtractor graphics, StandaloneLayout.Plot plot) {
        int x = left + plot.x(), y = top + plot.y();
        graphics.enableScissor(x, y, x + plot.width(), y + plot.height());
        try {
        graphics.fill(x, y, x + plot.width(), y + plot.height(), 0xff263331);
        if (terrain != null) {
            for (int row = 0; row < terrain.rows(); row++) {
                for (int col = 0; col < terrain.columns(); col++) {
                    int color = terrain.colors()[row * terrain.columns() + col];
                    if (color == 0) continue;
                    graphics.fill(x + col * plot.width() / terrain.columns(), y + row * plot.height() / terrain.rows(),
                            x + (col + 1) * plot.width() / terrain.columns(), y + (row + 1) * plot.height() / terrain.rows(), color);
                }
            }
        } else {
            for (int grid = 16; grid < plot.width(); grid += 16) {
                graphics.fill(x + grid, y, x + grid + 1, y + plot.height(), 0xff374744);
            }
            for (int grid = 16; grid < plot.height(); grid += 16) {
                graphics.fill(x, y + grid, x + plot.width(), y + grid + 1, 0xff374744);
            }
        }
        var pose = graphics.pose();
        for (int i = 1; i < plotPoints.size(); i++) {
            var a = plotPoints.get(i - 1);
            var b = plotPoints.get(i);
            int dx = b.x() - a.x(), dy = b.y() - a.y();
            if (dx == 0 && dy == 0) continue;
            pose.pushMatrix();
            pose.translate(x + a.x(), y + a.y());
            pose.rotate((float) Math.atan2(dy, dx));
            graphics.fill(0, -1, (int) Math.ceil(Math.hypot(dx, dy)), 1, 0xffffcc79);
            pose.popMatrix();
        }
        for (int i = 0; i < plotPoints.size(); i++) {
            var point = plotPoints.get(i);
            int size = i == 0 || i + 1 == plotPoints.size() ? 3 : 2;
            int color = i == 0 ? 0xff99ecc2 : i + 1 == plotPoints.size() ? 0xffffaa7a : 0xffffdc9c;
            graphics.fill(x + point.x() - size, y + point.y() - size,
                    x + point.x() + size, y + point.y() + size, color);
        }
        } finally { graphics.disableScissor(); }
    }

    @Override public void extractRenderState(GuiGraphicsExtractor graphics) {
        int mx = graphics.mouseX(), my = graphics.mouseY();
        float tick = graphics.partialTicks();
        dialogueFrame();
        if (layout.texture() == null || "true".equals(string(state, "keyboard_rows"))) {
            graphics.fill(left, top, left + layout.width(), top + layout.height(), 0xff514331);
            graphics.fill(left + 1, top + 1, left + layout.width() - 1, top + layout.height() - 1, 0xffead9bd);
            var field = layout.input();
            if (field != null) {
                graphics.fill(left + field.x() - 2, top + field.y() - 1,
                        left + field.x() + field.width() + 2, top + field.y() + field.height() + 1, 0xff9c8060);
                graphics.fill(left + field.x() - 1, top + field.y(),
                        left + field.x() + field.width() + 1, top + field.y() + field.height(), 0xfff8edda);
            }
        } else if (layout.backgroundHeight() == 0) {
            blit(graphics, layout.texture(), 0, 0, layout.width(), layout.height(), layout.textureWidth(), layout.textureHeight());
        } else {
            graphics.blit(GuiPipeline.TEXTURED, Identifier.fromNamespaceAndPath(id.getNamespace(), layout.texture()),
                    left, top + layout.backgroundY(), layout.backgroundU(), layout.backgroundV(), layout.cropWidth(), layout.backgroundHeight(),
                    layout.textureWidth(), layout.textureHeight(), 0xffffffff);
        }
        if (layout.plot() != null) extractPlot(graphics, layout.plot());
        var entry = selectedEntry();
        int color = layout.color();
        for (var layer : layout.layers()) {
            if (!visible(layer.tab()) || layer.selected() && entry == null) continue;
            if (layer.field() != null && !string(layer.selected() ? entry : state, layer.field()).equals(layer.equals())) continue;
            var frames = layer.frames();
            String frame = frames == null ? layer.atlas() : frames.get((animationTicks / layer.frameTicks()) % frames.size());
            atlas(graphics, frame, layer.x(), layer.y());
        }
        for (var t : layout.tabs()) atlas(graphics, visible(t.key()) ? t.active() : t.inactive(), t.x(), t.y());
        for (var list : layout.lists()) if (visible(list.tab())) {
            if (list.actionField() != null && (!dialogueComplete() || list == arrowList())) continue;
            if (layout.dialogue() != null && list.actionField() != null) {
                extractChoices(graphics, list, mx, my);
                continue;
            }
            var rows = rows(list.source());
            int start = offset(list);
            if (rows.isEmpty() && list.empty() != null) {
                var lines = wrap(list.empty(), list.width());
                for (int i = 0; i < Math.min(lines.size(), 2); i++) graphics.text(font, lines.get(i), left + list.x(), top + list.y() + i * 10, color, false);
            }
            for (int i = 0; i < list.count() && start + i < rows.size(); i++) {
                var row = rows.get(start + i);
                if (list.actionField() != null) {
                    int y = list.y() + i * list.spacing();
                    boolean keyboard = start + i == keyboardRow && "true".equals(string(state, "keyboard_rows"));
                    boolean hover = keyboard || hit(mx - left, my - top, list.x(), y, list.width(), list.spacing());
                    graphics.fill(left + list.x(), top + y, left + list.x() + list.width(), top + y + list.spacing() - 2,
                            hover ? 0xffe3c7a3 : 0xffd0b28c);
                    String iconId = string(row, "icon");
                    var icon = list.spacing() >= 18 && !iconId.isEmpty() ? icon(iconId) : ItemStack.EMPTY;
                    int iconWidth = icon.isEmpty() ? 0 : 20;
                    if (!icon.isEmpty()) graphics.item(icon, left + list.x() + 2, top + y + 1);
                    var lines = wrap(rowText(row, list), list.width() - 8 - iconWidth);
                    for (int n = 0; n < Math.min(lines.size(), (list.spacing() - 2) / 9); n++)
                        graphics.text(font, lines.get(n), left + list.x() + 4 + iconWidth, top + y + 2 + n * 9, color, false);
                    continue;
                }
                var value = font.plainSubstrByWidth(rowText(row, list), list.width());
                int ink = list.select() && selected.equals(string(row, "id")) ? 0xff8b0000 : color;
                text(graphics, value, list.x(), list.y() + i * list.spacing(), ink);
            }
            if (start > 0) text(graphics, "\u2191", list.x() + list.width() - 9, list.y(), color);
            if (start + list.count() < rows.size()) text(graphics, "\u2193", list.x() + list.width() - 9, list.y() + (list.count() - 1) * list.spacing(), color);
        }
        if (choicesAt >= 0 && arrowList() != null) {
            var arrow = layout.dialogue().arrow();
            int fade = "...".equals(dialogueText().trim()) ? arrow.ellipsisFadeMs() : arrow.fadeMs();
            int alpha = Math.round(255 * Math.clamp((now() - choicesAt - arrowDelay()) / (float)fade, 0, 1));
            if (alpha > 0) graphics.blit(GuiPipeline.TEXTURED,
                    Identifier.fromNamespaceAndPath(id.getNamespace(), layout.texture()),
                    left + arrow.x(), top + arrow.y(), arrow.u(), arrow.v(), arrow.width(), arrow.height(),
                    layout.textureWidth(), layout.textureHeight(), (alpha << 24) | 0xffffff);
        }
        for (var label : layout.labels()) if (visible(label.tab()) && (!label.selected() || entry != null)) {
            String value = string(label.selected() ? entry : state, label.field());
            List<FormattedCharSequence> lines;
            if (layout.dialogue() != null && label.field().equals(layout.dialogue().field())) {
                var full = dialogueComponent();
                lines = font.split(visiblePrefix(full, visibleCount(full.getString())), label.width());
            } else lines = wrap(value, label.width());
            for (int i = 0; i < Math.min(lines.size(), label.lines()); i++) {
                var line = lines.get(i);
                int x = label.x() + (label.center() ? Math.max(0, (label.width() - font.width(line)) / 2) : 0);
                graphics.text(font, line, left + x, top + label.y() + i * 9, color, false);
            }
        }
        var p = layout.pages();
        if (p != null && visible(p.tab()) && entry != null) {
            var lines = pageLines();
            int total = totalPages(lines);
            page = Math.clamp(page, 0, total - 1);
            int overview = overviewPages(lines);
            var sections = sections();
            if (page < overview) {
                for (int i = 0; i < p.lines() && page * p.lines() + i < lines.size(); i++)
                    graphics.text(font, lines.get(page * p.lines() + i), left + p.x(), top + p.y() + i * p.spacing(), color, false);
            } else {
                var section = sections.get(page - overview);
                text(graphics, string(section, "label"), p.x(), p.y(), color);
                var items = p.itemField() == null || !section.isJsonObject() ? null : section.getAsJsonObject().get(p.itemField());
                if (items != null && items.isJsonArray()) {
                    int count = Math.min(items.getAsJsonArray().size(), (p.lines() * p.spacing() - 10) / 18);
                    for (int i = 0; i < count; i++) {
                        var item = items.getAsJsonArray().get(i);
                        if (!item.isJsonPrimitive() || !item.getAsJsonPrimitive().isString()) continue;
                        var stack = icon(item.getAsString());
                        if (stack.isEmpty()) continue;
                        int x = p.x() + 2, y = p.y() + 10 + i * 18;
                        graphics.item(stack, left + x, top + y);
                        text(graphics, stack.getHoverName().getString(), x + 18, y + 4, color);
                    }
                } else {
                    var body = wrap(string(section, "body"), p.width());
                    for (int i = 0; i < Math.min(p.lines() - 1, body.size()); i++)
                        graphics.text(font, body.get(i), left + p.x(), top + p.y() + (i + 1) * p.spacing(), color, false);
                }
            }
            if (!sections.isEmpty()) {
                text(graphics, "1. Overview", p.sectionX(), p.sectionY(), page < overview ? 0xff8b0000 : color);
                for (int i = 0; i < Math.min(2, sections.size()); i++)
                    text(graphics, (i + 2) + ". " + string(sections.get(i), "label"), p.sectionX(), p.sectionY() + (i + 1) * 10,
                            page == overview + i ? 0xff8b0000 : color);
            }
            if (total > 1) {
                text(graphics, (page + 1) + "/" + total, p.navX() - 7, p.navY(), color);
                if (page > 0) text(graphics, "<", p.navX() - 20, p.navY(), color);
                if (page + 1 < total) text(graphics, ">", p.navX() + 13, p.navY(), color);
            }
        }
        for (var control : layout.controls()) if (visible(control.tab()) && (!control.selected() || entry != null)) {
            atlas(graphics, control.atlas(), control.x(), control.y());
            var a = layout.atlases().get(control.atlas());
            if (hit(mx - left, my - top, control.x(), control.y(), a.width(), a.height()))
                graphics.setTooltipForNextFrame(Component.literal(control.label()), mx, my);
        }
        if (layout.form() != null) {
            for (var choice : layout.form().choices()) {
                graphics.text(font, choice.options().get(formChoices.get(choice.name())), left + choice.x() + 4,
                        top + choice.y() + 6, 0xffffffff, true);
                if (hit(mx - left, my - top, choice.x(), choice.y(), choice.width(), choice.height())) {
                    graphics.setTooltipForNextFrame(Component.literal(choice.label()), mx, my);
                }
            }
            if (layout.form().icons() != null) for (var icon : layout.form().icons()) {
                var stack = formIcons.get(icon.model());
                if (stack == null) continue;
                var pose = graphics.pose();
                pose.pushMatrix();
                try {
                    pose.translate(left + icon.x(), top + icon.y());
                    pose.scale(icon.size() / 16.0f);
                    graphics.item(stack, 0, 0);
                } finally {
                    pose.popMatrix();
                }
            }
        }
        extractItemGrids(graphics, mx, my);
        super.extractRenderState(graphics);
        if (layout.previews() != null) for (var definition : layout.previews())
            if (visible(definition.tab())) preview(graphics, definition, entry, mx, my, tick);
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        if (gridClicked(event)) return true;
        var map = layout.plot();
        if (event.button() == 1 && terrain != null && map != null && map.explored()
                && ExploredTerrain.available()
                && hit(event.x() - left, event.y() - top, map.x(), map.y(), map.width(), map.height())) {
            panning = true;
            panX = terrain.x();
            panZ = terrain.z();
            return true;
        }
        // Keep explored-map input unchanged until panning and zoom are verified.
        int primaryButton = map != null && map.explored() ? 0 : InputConstants.MOUSE_BUTTON_LEFT;
        if (event.button() != primaryButton) return super.mouseClicked(event, doubleClick);
        if (advanceDialogue()) return true;
        if (layout.dialogue() != null) {
            if (!nameInput()) for (var list : layout.lists()) if (list.actionField() != null && visible(list.tab())) {
                var c = choices(list);
                if (event.y() < c.top() || event.y() >= c.bottom()) continue;
                int rowY = c.top() - choiceScroll;
                for (var choice : c.rows()) {
                    if (hit(event.x(), event.y(), c.x() - 4, rowY - 2, c.width() + 8, choice.height() + 4)) {
                        sendRow(list, choice.row());
                        return true;
                    }
                    rowY += choice.height() + 5;
                }
            }
            return super.mouseClicked(event, doubleClick);
        }
        double x = event.x() - left, y = event.y() - top;
        var plot = layout.plot();
        if (terrain != null && plot != null && input != null && input.isVisible()
                && hit(x, y, plot.x(), plot.y(), plot.width(), plot.height())) {
            int wx = terrain.worldX(x - plot.x(), plot), wz = terrain.worldZ(y - plot.y(), plot);
            var sample = plot.explored() ? ExploredTerrain.at(wx, wz) : null;
            input.setValue(sample == null ? wx + " " + wz : wx + " " + sample.y() + " " + wz + " 0");
            setFocused(input);
            return true;
        }
        for (var t : layout.tabs()) if (hit(x, y, t.x(), t.y(), t.width(), t.height())) {
            tab = t.key();
            page = 0;
            inputVisibility();
            gridVisibility();
            return true;
        }
        var entry = selectedEntry();
        for (var control : layout.controls()) if (visible(control.tab()) && (!control.selected() || entry != null)) {
            var a = layout.atlases().get(control.atlas());
            if (!hit(x, y, control.x(), control.y(), a.width(), a.height())) continue;
            if (layout.form() != null && layout.form().action().equals(control.action())) {
                submitForm();
                return true;
            }
            String action = string(control.selected() ? entry : state, control.action());
            String value = control.input() && input != null ? input.getValue().trim() : "";
            if (waiting || action.isEmpty() || control.input() && value.isEmpty()) return true;
            Runnable send = () -> {
                waiting = true;
                PackScreens.click(token, action, value);
                if (control.input() && input != null) input.setValue("");
            };
            if (control.confirm() != null) {
                minecraft.gui.setScreen(new ConfirmScreen(yes -> { minecraft.gui.setScreen(this); if (yes) send.run(); },
                    Component.literal(control.label()), Component.literal(control.confirm())));
            } else send.run();
            return true;
        }
        var p = layout.pages();
        if (p != null && visible(p.tab()) && entry != null && !sections().isEmpty()
                && hit(x, y, p.sectionX(), p.sectionY(), p.sectionWidth(), (Math.min(2, sections().size()) + 1) * 10)) {
            int section = (int)(y - p.sectionY()) / 10;
            page = section == 0 ? 0 : overviewPages(pageLines()) + section - 1;
            return true;
        }
        if (p != null && visible(p.tab()) && entry != null && hit(x, y, p.navX() - 25, p.navY(), 50, 10)) {
            if (x < p.navX() - 10) page = Math.max(0, page - 1);
            if (x > p.navX() + 10) page = Math.min(totalPages(pageLines()) - 1, page + 1);
            return true;
        }
        for (var list : layout.lists()) if ((list.select() || list.actionField() != null || list.copyField() != null) && visible(list.tab()) && hit(x, y, list.x(), list.y(), list.width(), list.count() * list.spacing())) {
            var rows = rows(list.source());
            int index = offset(list) + (int)(y - list.y()) / list.spacing();
            if (index < rows.size()) {
                var row = rows.get(index);
                if (list.copyField() != null) {
                    String value = string(row, list.copyField());
                    if (!value.isEmpty() && value.length() <= 128) minecraft.keyboardHandler.setClipboard(value);
                } else if (list.actionField() != null) {
                    sendRow(list, row);
                } else { selected = string(row, "id"); page = 0; }
                return true;
            }
        }
        return super.mouseClicked(event, doubleClick);
    }

    @Override public boolean keyPressed(KeyEvent event) {
        boolean enter = event.key() == InputConstants.KEY_RETURN || event.key() == InputConstants.KEY_NUMPADENTER;
        if (enter && layout.form() != null) {
            submitForm();
            return true;
        }
        if ("true".equals(string(state, "keyboard_rows"))) {
            for (var list : layout.lists()) if (list.actionField() != null && visible(list.tab())) {
                var choices = rows(list.source());
                if (choices.isEmpty()) continue;
                if (enter) {
                    sendRow(list, choices.get(Math.clamp(keyboardRow, 0, choices.size() - 1)));
                    return true;
                }
                if (event.key() == InputConstants.KEY_UP || event.key() == InputConstants.KEY_DOWN) {
                    keyboardRow = Math.clamp(keyboardRow + (event.key() == InputConstants.KEY_DOWN ? 1 : -1), 0, choices.size() - 1);
                    int start = offset(list);
                    if (keyboardRow < start) offsets.put(list.source(), keyboardRow);
                    else if (keyboardRow >= start + list.count()) offsets.put(list.source(), keyboardRow - list.count() + 1);
                    return true;
                }
            }
        }
        if ((enter || event.key() == InputConstants.KEY_SPACE) && advanceDialogue()) return true;
        if (enter && layout.dialogue() != null && dialogueComplete() && "true".equals(string(state, "name_input"))) {
            submitName();
            return true;
        }
        return super.keyPressed(event);
    }

    @Override public boolean mouseDragged(MouseButtonEvent event, double dx, double dy) {
        if (panning && event.button() == 1 && terrain != null && layout.plot() != null) {
            var plot = layout.plot();
            panX -= dx * terrain.columns() * terrain.step() / plot.width();
            panZ -= dy * terrain.rows() * terrain.step() / plot.height();
            terrain = terrain.view(Math.round(panX), Math.round(panZ), terrain.step());
            refreshPlot();
            return true;
        }
        return super.mouseDragged(event, dx, dy);
    }

    @Override public boolean mouseReleased(MouseButtonEvent event) {
        if (panning && event.button() == 1) {
            panning = false;
            return true;
        }
        return super.mouseReleased(event);
    }

    @Override public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
        if (gridScrolled(mx, my, vertical)) return true;
        if (!dialogueComplete()) return true;
        if (layout.dialogue() != null) {
            if (!nameInput() && arrowList() == null && vertical != 0)
                for (var list : layout.lists()) if (list.actionField() != null && visible(list.tab())) {
                    var c = choices(list);
                    if (hit(mx, my, c.x() - 4, c.top(), c.width() + 8, c.bottom() - c.top())) {
                        choiceScroll = Math.clamp(choiceScroll + (int)Math.round(-vertical * 18), 0, c.maxScroll());
                        return true;
                    }
                }
            return super.mouseScrolled(mx, my, horizontal, vertical);
        }
        if (vertical != 0) {
            var plot = layout.plot();
            if (plot != null && plot.explored() && terrain != null && ExploredTerrain.available()
                    && hit(mx - left, my - top, plot.x(), plot.y(), plot.width(), plot.height())) {
                terrain = terrain.zoom(mx - left - plot.x(), my - top - plot.y(), plot, vertical > 0);
                refreshPlot();
                return true;
            }
            if (layout.form() != null) for (var choice : layout.form().choices()) {
                if (hit(mx - left, my - top, choice.x(), choice.y(), choice.width(), choice.height())) {
                    int next = formChoices.get(choice.name()) + (vertical > 0 ? 1 : -1);
                    formChoices.put(choice.name(), Math.clamp(next, 0, choice.options().size() - 1));
                    return true;
                }
            }
            for (var list : layout.lists()) if (visible(list.tab()) && hit(mx-left, my-top, list.x(), list.y(), list.width(), list.count()*list.spacing())) {
                offsets.put(list.source(), Math.clamp(offset(list) + (vertical < 0 ? 1 : -1), 0, Math.max(0, rows(list.source()).size()-list.count())));
                return true;
            }
        }
        return super.mouseScrolled(mx, my, horizontal, vertical);
    }
}
