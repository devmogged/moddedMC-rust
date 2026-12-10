package dev.moddedmc.companion.ponder;

import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.resources.language.I18n;
import dev.moddedmc.companion.ponder.PonderIndex.Group;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import org.jspecify.annotations.Nullable;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;

/** The tags of the current storyboard, then its components and ordered groups. */
final class PonderCatalogScreen extends Screen {
    private final Screen parent;
    private final List<Identifier> tags;
    private final @Nullable Identifier tag;
    private final @Nullable Group group;
    private int page;

    private record Row(Component label, Runnable open) {}

    PonderCatalogScreen(Screen parent, List<Identifier> tags) {
        this(parent, tags, null, null);
    }

    private PonderCatalogScreen(Screen parent, List<Identifier> tags,
                                @Nullable Identifier tag, @Nullable Group group) {
        super(group != null ? Component.translatable(group.title()) : tag != null
                ? Component.translatable(PonderIndex.tagKey(tag)) : Component.literal("Ponder tags"));
        this.parent = parent;
        this.tags = tags;
        this.tag = tag;
        this.group = group;
    }

    private List<Row> rows() {
        List<Row> rows = new ArrayList<>();
        if (tag == null) {
            for (Identifier id : tags) rows.add(new Row(Component.translatable(PonderIndex.tagKey(id)),
                    () -> minecraft.gui.setScreen(new PonderCatalogScreen(this, tags, id, null))));
            return rows;
        }
        var groups = new HashSet<Identifier>();
        for (var entry : PonderIndex.entries(tag)) {
            if (group == null && entry.group() != null) {
                var g = entry.group();
                if (groups.add(g.id())) rows.add(new Row(Component.translatable(g.title()),
                        () -> minecraft.gui.setScreen(new PonderCatalogScreen(this, tags, tag, g))));
            } else if (group == null || entry.group() != null && entry.group().id().equals(group.id())) {
                var item = entry.item();
                String suffix = item.getNamespace() + "." + item.getPath().replace('/', '.');
                String key = "item." + suffix;
                if (I18n.get(key).equals(key)) key = "block." + suffix;
                Component label = !I18n.get(key).equals(key) ? Component.translatable(key) : Component.literal(item.toString());
                rows.add(new Row(label, () -> PonderIndex.open(minecraft, this,
                        PonderPlayback.stack(item.toString()), item)));
            }
        }
        return rows;
    }

    @Override
    protected void init() {
        List<Row> rows = rows();
        int capacity = Math.max(1, (height - 80) / 24);
        int pages = Math.max(1, (rows.size() + capacity - 1) / capacity);
        page = Math.min(page, pages - 1);
        int buttonWidth = Math.min(260, width - 24);
        int left = (width - buttonWidth) / 2;
        for (int i = 0; i < capacity && page * capacity + i < rows.size(); i++) {
            Row row = rows.get(page * capacity + i);
            addRenderableWidget(Button.builder(row.label(), ignored -> row.open().run())
                    .bounds(left, 40 + 24 * i, buttonWidth, 20).build());
        }
        addRenderableWidget(Button.builder(Component.literal("Back"), ignored -> onClose())
                .bounds(width / 2 - 40, height - 26, 80, 20).build());
        if (pages > 1) {
            var previous = addRenderableWidget(Button.builder(Component.literal("<"), ignored -> changePage(-1))
                    .bounds(width / 2 - 68, height - 26, 24, 20).build());
            previous.active = page > 0;
            var next = addRenderableWidget(Button.builder(Component.literal(">"), ignored -> changePage(1))
                    .bounds(width / 2 + 44, height - 26, 24, 20).build());
            next.active = page < pages - 1;
        }
    }

    private void changePage(int delta) {
        page += delta;
        clearWidgets();
        init();
    }

    @Override
    public void extractBackground(GuiGraphicsExtractor graphics, int mouseX, int mouseY, float partial) {
        graphics.fillGradient(0, 0, width, height, 0xFF101014, 0xFF1C1C24);
    }

    @Override
    public void extractRenderState(GuiGraphicsExtractor graphics, int mouseX, int mouseY, float partial) {
        super.extractRenderState(graphics, mouseX, mouseY, partial);
        graphics.text(font, title, (width - font.width(title)) / 2, 12, 0xFFF2F2F2, false);
    }

    @Override
    public void onClose() {
        minecraft.gui.setScreen(parent);
    }

    @Override
    public boolean isPauseScreen() {
        return false;
    }
}
