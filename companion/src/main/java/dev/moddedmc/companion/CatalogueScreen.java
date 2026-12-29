package dev.moddedmc.companion;

import com.google.gson.Gson;
import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.companion.mixin.GuiGraphicsExtractorAccessor;
import io.netty.buffer.Unpooled;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.inventory.SlotGroup;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.screens.inventory.tooltip.DefaultTooltipPositioner;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import org.jspecify.annotations.Nullable;

/** The grid is a view of server stock. Only the native menu owns real slots and the cursor. */
final class CatalogueScreen extends NativeInventoryScreen {
    private static final Gson GSON = new Gson();
    private static WeakReference<CatalogueScreen> current = new WeakReference<>(null);

    record Geometry(NativeScreens.Layout layout, int[] grid, int[] search, int[] scroll) {
        boolean valid(int count) {
            return layout != null && layout.valid(count, 640)
                    && grid != null && grid.length == 4 && grid[0] >= 0 && grid[1] >= 0
                    && grid[2] > 0 && grid[3] > 0 && (long)grid[2] * grid[3] <= 1024
                    && grid[0] + grid[2] * 18L - 2 <= layout.width()
                    && grid[1] + grid[3] * 18L - 2 <= layout.height()
                    && search != null && search.length == 3 && search[0] >= 0 && search[1] >= 0
                    && search[2] >= 16 && search[0] + (long)search[2] <= layout.width()
                    && search[1] + 9L <= layout.height()
                    && scroll != null && scroll.length == 2 && scroll[0] != scroll[1]
                    && scroll[0] >= 0 && scroll[0] < count && scroll[1] >= 0 && scroll[1] < count;
        }
    }

    private record Entry(ItemStack stack, long total) {}
    private record Page(long token, Entry[] entries) {}

    private final SearchScreen fallback;
    private final List<Slot> original;
    private final NativeScreens.Message open;
    private final Geometry geometry;
    private final String descriptor;
    private CatalogueSearch search;
    private final CatalogueButton[] buttons;
    private final ItemStack[] buttonItems;
    private boolean focusInitialized, viewerInitialized;
    private Page page;
    private int sequence;
    private boolean gridClick, restoring;

    private CatalogueScreen(Minecraft client, SearchScreen fallback, List<Slot> original,
            Geometry geometry, String descriptor, Page page) {
        super(fallback.getMenu(), client.player.getInventory(), fallback.getTitle(), new NativeScreens.Message(
                fallback.open.menu(), fallback.open.token(), geometry.layout(),
                new NativeScreens.State("", -1, 0), null, 0));
        this.fallback = fallback;
        this.original = original;
        this.open = fallback.open;
        this.geometry = geometry;
        this.buttons = new CatalogueButton[menu.getRowCount() * 9];
        this.buttonItems = new ItemStack[buttons.length];
        this.descriptor = descriptor;
        this.page = page;
    }

    private record Frame(long session, Geometry geometry, String descriptor, Page page) {}

    private static Frame decode(Minecraft client, ChestMenu menu, byte[] bytes) {
        var buf = new RegistryFriendlyByteBuf(Unpooled.wrappedBuffer(bytes), client.level.registryAccess());
        try {
            buf.skipBytes(2);
            if (buf.readUnsignedByte() != menu.containerId) return null;
            long session = buf.readLong(), token = buf.readLong();
            int length = buf.readUnsignedShort();
            if (session <= 0 || token <= 0 || length < 1 || length > 8192 || length > buf.readableBytes()) return null;
            String descriptor = buf.readCharSequence(length, StandardCharsets.UTF_8).toString();
            var geometry = GSON.fromJson(descriptor, Geometry.class);
            if (geometry == null || !geometry.valid(menu.getRowCount() * 9)) return null;
            int count = buf.readUnsignedShort();
            if (count > geometry.grid[2] * geometry.grid[3]) return null;
            var entries = new Entry[count];
            for (int i = 0; i < count; i++) {
                long total = buf.readLong();
                int size = buf.readInt();
                if (total == 0 || size < 1 || size > 160 * 1024 || size > buf.readableBytes()) return null;
                var input = new RegistryFriendlyByteBuf(buf.readSlice(size), client.level.registryAccess());
                var stack = ItemStack.OPTIONAL_UNTRUSTED_STREAM_CODEC.decode(input);
                if (stack.isEmpty() || input.isReadable()) return null;
                entries[i] = new Entry(stack, total);
            }
            if (buf.isReadable()) return null;
            return new Frame(session, geometry, descriptor, new Page(token, entries));
        } catch (RuntimeException invalid) {
            // Codec and JSON failures must not partially replace a page.
            return null;
        } finally {
            buf.release();
        }
    }

    static void receive(Minecraft client, byte[] bytes) {
        if (client.level == null || !(client.player.containerMenu instanceof ChestMenu menu)) return;
        var frame = decode(client, menu, bytes);
        if (frame == null) return;
        if (client.gui.screen() instanceof SearchScreen fallback && fallback.getMenu() == menu
                && fallback.open.token() == frame.session) {
            var screen = new CatalogueScreen(client, fallback, List.copyOf(menu.slots),
                    frame.geometry, frame.descriptor, frame.page);
            current = new WeakReference<>(screen);
            client.gui.setScreen(screen);
        } else {
            // A recipe viewer can cover the inventory without closing its menu.
            var screen = current.get();
            if (screen != null && screen.getMenu() == menu && screen.open.token() == frame.session
                    && screen.page.token < frame.page.token && screen.descriptor.equals(frame.descriptor)) {
                screen.page = frame.page;
            }
        }
    }

    static void restore(Minecraft client, long session) {
        var screen = current.get();
        if (screen == null || screen.getMenu() != client.player.containerMenu || screen.open.token() != session) return;
        screen.restoring = true;
        if (client.gui.screen() == screen) screen.restoreChest();
    }

    private void restoreChest() {
        current.clear();
        for (int i = 0; i < original.size(); i++) menu.slots.set(i, original.get(i));
        fallback.resume(search);
        minecraft.gui.setScreen(fallback);
    }

    @Override protected void init() {
        super.init();
        boolean focused = search != null && search.isFocused();
        int[] field = geometry.search;
        search = addRenderableWidget(new CatalogueSearch(font, leftPos + field[0], topPos + field[1],
                field[2], 9, open, search));
        search.setBordered(false);
        search.setTextColor(0xffffffff);
        if (focused) setFocused(search);
        updateButtons();
    }

    private void updateButtons() {
        boolean linked = false;
        for (var position : geometry.layout.slots()) {
            if (position.role() != NativeScreens.CONTROL) continue;
            int index = position.index();
            ItemStack item = menu.slots.get(index).getItem();
            if (item != buttonItems[index]) {
                buttonItems[index] = item;
                buttons[index] = CatalogueButton.read(position, item, geometry.layout);
            }
            var button = buttons[index];
            if (button == null) continue;
            if (button.kind().equals("focus") && !focusInitialized) {
                focusInitialized = true;
                if (button.selected()) setFocused(search);
            }
            if (button.kind().equals("viewer") && button.visible()) {
                search.linkViewer(button.selected(), !viewerInitialized);
                viewerInitialized = true;
                linked = true;
            }
        }
        if (!linked) search.linkViewer(false, false);
    }

    @Override boolean replacedControl(int index) {
        return buttons != null && index >= 0 && index < buttons.length && buttons[index] != null;
    }

    private CatalogueButton buttonAt(double x, double y) {
        for (var button : buttons) {
            if (button != null && button.contains(x - leftPos, y - topPos)) return button;
        }
        return null;
    }

    @Override protected void containerTick() {
        if (restoring) {
            restoreChest();
            return;
        }
        super.containerTick();
        updateButtons();
        search.tickSearch();
    }

    // Preserve the release's grid and slot spacing even when the current GUI scale is too large.
    private float scale() {
        return Math.min(1F, Math.min((float)width / imageWidth, (float)height / imageHeight));
    }

    private double local(double position, int size) {
        return (position - size / 2.0) / scale() + size / 2.0;
    }

    private MouseButtonEvent local(MouseButtonEvent event) {
        return new MouseButtonEvent(local(event.x(), width), local(event.y(), height), event.buttonInfo());
    }

    private void beginPanel(GuiGraphicsExtractor g) {
        var pose = g.pose();
        pose.pushMatrix();
        float scale = scale();
        pose.translate(width * (1 - scale) * 0.5F, height * (1 - scale) * 0.5F);
        pose.scale(scale, scale);
    }

    @Override public void extractRenderState(GuiGraphicsExtractor g) {
        var cursor = (GuiGraphicsExtractorAccessor) g;
        int mx = cursor.moddedmc$mouseX(), my = cursor.moddedmc$mouseY();
        beginPanel(g);
        cursor.moddedmc$setMouseX((int)Math.floor(local(mx, width)));
        cursor.moddedmc$setMouseY((int)Math.floor(local(my, height)));
        try {
            super.extractRenderState(g);
        } finally {
            cursor.moddedmc$setMouseX(mx);
            cursor.moddedmc$setMouseY(my);
            g.pose().popMatrix();
        }
        if (menu.getCarried().isEmpty()) tooltip(g, g.mouseX(), g.mouseY());
    }

    private int cell(double mx, double my) {
        int[] grid = geometry.grid;
        double x = mx - leftPos - grid[0] + 1, y = my - topPos - grid[1] + 1;
        if (x < 0 || x >= 18 * grid[2] || y < 0 || y >= 18 * grid[3]) return -1;
        return (int)y / 18 * grid[2] + (int)x / 18;
    }

    // Screen extracts the backdrop in a separate pass before the inventory.
    @Override void extractPanel(GuiGraphicsExtractor g, int mx, int my) {
        beginPanel(g);
        try {
            super.extractPanel(g, mx, my);
            double x = local(mx, width), y = local(my, height);
            extractGrid(g, cell(x, y));
            var hovered = buttonAt(x, y);
            for (var button : buttons) {
                if (button != null) button.draw(g, leftPos, topPos, button == hovered, buttonItems[button.slot()]);
            }
        } finally {
            g.pose().popMatrix();
        }
    }

    private void extractGrid(GuiGraphicsExtractor g, int hover) {
        int[] grid = geometry.grid;
        if (!hasBackgroundTexture()) {
            int[] field = geometry.search;
            int x = leftPos + field[0], y = topPos + field[1];
            g.fill(x - 2, y - 2, x + field[2] + 2, y + 11, 0xff373737);
        }
        for (int i = 0; i < grid[2] * grid[3]; i++) {
            int x = leftPos + grid[0] + i % grid[2] * 18;
            int y = topPos + grid[1] + i / grid[2] * 18;
            if (!hasBackgroundTexture()) {
                g.fill(x - 1, y - 1, x + 17, y + 17, 0xff525252);
                g.fill(x, y, x + 17, y + 17, 0xff8b8b8b);
            }
            if (hover == i) g.fill(x, y, x + 16, y + 16, 0x80ffffff);
            if (i >= page.entries.length) continue;
            var entry = page.entries[i];
            g.item(entry.stack, x, y);
            if (entry.total != 1) {
                String label = Long.toUnsignedString(entry.total);
                float scale = Math.min(0.85F, 16F / Math.max(1, font.width(label)));
                var pose = g.pose();
                pose.pushMatrix();
                pose.translate(x + 17 - scale * font.width(label), y + 16 - scale * 9);
                pose.scale(scale, scale);
                g.text(font, label, 0, 0, 0xffffffff, true);
                pose.popMatrix();
            }
        }
    }

    @Override protected void extractLabels(GuiGraphicsExtractor g) {}

    // Slots place their tooltip in panel coordinates, so a scaled panel replaces it at the real cursor.
    private void tooltip(GuiGraphicsExtractor g, int mx, int my) {
        double x = local(mx, width), y = local(my, height);
        var button = buttonAt(x, y);
        if (button != null) {
            g.setTooltipForNextFrame(font, buttonItems[button.slot()].getHoverName(), mx, my);
            return;
        }
        int index = cell(x, y);
        var hovered = scale() < 1F ? getHoveredSlot() : null;
        ItemStack stack = index >= 0 && index < page.entries.length ? page.entries[index].stack
                : hovered != null ? hovered.slot().getItem() : ItemStack.EMPTY;
        if (stack.isEmpty()) return;
        g.setTooltipForNextFrame(font, getTooltipFromItem(minecraft, stack).stream()
                        .map(Component::getVisualOrderText).toList(), stack.getTooltipImage(),
                DefaultTooltipPositioner.INSTANCE, mx, my, true, stack.get(DataComponents.TOOLTIP_STYLE));
    }

    @Override protected @Nullable SlotWidget getHoveredSlot() {
        var mouse = minecraft.mouseHandler;
        double x = local(mouse.getScaledXPos(minecraft.getWindow()), width);
        double y = local(mouse.getScaledYPos(minecraft.getWindow()), height);
        for (var child : children()) {
            if (!(child instanceof SlotGroup group)) continue;
            for (var slot : group.children()) if (slot.isMouseOver(x, y)) return slot;
        }
        return null;
    }

    private void control(int index) {
        if (minecraft.gameMode != null && minecraft.player != null) {
            minecraft.gameMode.handleContainerInput(menu.containerId, index, 0, ContainerInput.PICKUP, minecraft.player);
        }
    }

    @Override void sendControl(int index) {
        control(index);
    }

    @Override public boolean mouseClicked(MouseButtonEvent raw, boolean doubleClick) {
        var event = local(raw);
        gridClick = false;
        if (search.isMouseOver(event.x(), event.y())) {
            if (event.button() == InputConstants.MOUSE_BUTTON_RIGHT) {
                setFocused(search);
                search.clearSearch();
                return true;
            }
        } else if (search.isFocused()) {
            setFocused(null);
        }
        var clicked = buttonAt(event.x(), event.y());
        if (clicked != null) {
            gridClick = true;
            if (event.button() == InputConstants.MOUSE_BUTTON_LEFT && menu.getCarried().isEmpty()) {
                if (clicked.kind().equals("viewer")) CatalogueSearch.shareViewerText(!clicked.selected());
                control(clicked.slot());
            }
            return true;
        }
        int index = cell(event.x(), event.y());
        if (index < 0) return super.mouseClicked(event, doubleClick);
        gridClick = true;
        if (event.button() == InputConstants.MOUSE_BUTTON_LEFT || event.button() == InputConstants.MOUSE_BUTTON_RIGHT) {
            int button = event.button() == InputConstants.MOUSE_BUTTON_LEFT ? 0 : 1;
            boolean empty = menu.getCarried().isEmpty();
            if (!empty || index < page.entries.length) {
                boolean single = (event.hasAltDown() || event.hasControlDown()) && button == 0;
                int kind = empty && event.hasShiftDown() ? 1 : empty && single ? 2 : 0;
                NativeScreens.cell(page.token, ++sequence, index, kind, button);
            }
        }
        return true;
    }

    @Override public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
        double x = local(mx, width), y = local(my, height);
        if (vertical == 0 || cell(x, y) < 0) return super.mouseScrolled(x, y, horizontal, vertical);
        int slot = geometry.scroll[vertical > 0 ? 0 : 1];
        if (menu.slots.get(slot).hasItem()) control(slot);
        return true;
    }

    @Override public boolean mouseReleased(MouseButtonEvent event) {
        if (gridClick) { gridClick = false; return true; }
        return super.mouseReleased(local(event));
    }

    @Override public boolean mouseDragged(MouseButtonEvent event, double dx, double dy) {
        return gridClick || super.mouseDragged(local(event), dx / scale(), dy / scale());
    }

    @Override public boolean keyPressed(KeyEvent event) {
        return search.capture(event) || super.keyPressed(event);
    }
}
