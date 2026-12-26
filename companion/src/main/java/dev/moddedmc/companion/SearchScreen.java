package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.ContainerScreen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;

/** A native chest with a search field. The menu keeps all of its original slots and click rules. */
final class SearchScreen extends ContainerScreen {
    final NativeScreens.Message open;
    final GridHistory.Cache gridHistory = new GridHistory.Cache();
    private CatalogueSearch search;
    private final boolean statusTitle;
    private long insertToken, insertRows, previewRows, resultPreviewToken, resultRows;
    private int insertSequence;
    private record Press(int index, int button, int revision, net.minecraft.world.item.ItemStack cursor,
                         net.minecraft.world.item.ItemStack row) {}
    private Press insertPress;
    private long wheelToken;
    private int wheelSequence;
    private long wheelSamples;
    private final java.util.ArrayDeque<Notch> notches = new java.util.ArrayDeque<>();
    private int sentRevision = -1, waitTicks;
    private record Notch(int slot, int mode, net.minecraft.world.item.ItemStack sample) {}
    private CustomData lastStatus;
    private Component statusLabel;

    SearchScreen(ChestMenu menu, Inventory inventory, Component title, NativeScreens.Message open) {
        super(menu, inventory, title);
        this.open = open;
        // Only the server's typed opening opts in. Never infer a title from
        // the player's inventory, search results, or a renamed menu/item.
        statusTitle = menu.getRowCount() == 6 && "moddedmc:screen/moddedmc:search_status_47"
                .equals(title.getStyle().getInsertion());
    }

    @Override public Component getTitle() {
        if (!statusTitle) return super.getTitle();
        var button = menu.getSlot(47).getItem();
        var data = button.is(Items.HOPPER) ? button.get(DataComponents.CUSTOM_DATA) : null;
        if (data != lastStatus) {
            lastStatus = data;
            statusLabel = null;
            if (data != null) {
                var label = data.copyTag().getCompoundOrEmpty("moddedmc:screen_state")
                        .getStringOr("search_title", "");
                if (!label.isEmpty() && label.length() <= 128 && label.chars().noneMatch(Character::isISOControl))
                    statusLabel = Component.literal(label).withStyle(super.getTitle().getStyle());
            }
        }
        return statusLabel != null ? statusLabel : super.getTitle();
    }

    void resume(CatalogueSearch previous) {
        search = previous;
    }

    @Override protected void init() {
        super.init();
        boolean focused = search != null && search.isFocused();
        search = addRenderableWidget(new CatalogueSearch(font, leftPos + 7, topPos + 3, imageWidth - 14,
                13, open, search));
        if (focused) setFocused(search);
    }

    @Override protected void extractLabels(GuiGraphicsExtractor graphics, int mx, int my) {
        var clipped = font.substrByWidth(getTitle(), imageWidth - 16);
        graphics.text(font, net.minecraft.locale.Language.getInstance().getVisualOrder(clipped),
                inventoryLabelX, inventoryLabelY, 0xff404040, false);
    }

    @Override protected void containerTick() {
        super.containerTick();
        search.tickSearch();
        if (waitTicks != 0) --waitTicks;
        drainWheel();
    }

    void enableInsert(long searchToken, long token, long rows) {
        if (open.token() == searchToken && token > 0 && rows != 0 && insertToken == 0 && wheelToken == 0) {
            insertToken = token;
            insertRows = rows;
        }
    }

    // The server can change the displayed craftable subset without replacing this search screen.
    void enablePreview(long searchToken, long token, long rows) {
        if (open.token() == searchToken && insertToken != 0 && insertToken == token && (rows & ~insertRows) == 0) {
            previewRows = rows;
        }
    }

    void enableResultPreview(long searchToken, long token, long cells, long rows) {
        if (open.token() == searchToken && token > 0 && cells != 0 && (rows & ~cells) == 0
                && insertToken == 0 && wheelToken == 0 && (resultPreviewToken == 0 || resultPreviewToken == token)) {
            resultPreviewToken = token;
            resultRows = cells;
            previewRows = rows;
        }
    }

    private boolean commandDown() {
        return net.minecraft.util.Util.getPlatform() == net.minecraft.util.Util.OS.OSX
                ? InputConstants.isKeyDown(InputConstants.KEY_LGUI) || InputConstants.isKeyDown(InputConstants.KEY_RGUI)
                : minecraft.hasControlDown();
    }

    private int insertTarget(MouseButtonEvent event) {
        long rows = insertRows;
        if (resultPreviewToken != 0 && menu.getCarried().isEmpty()) rows = resultRows;
        if (rows == 0 || minecraft.player == null || minecraft.player.containerMenu != menu
                || minecraft.player.isSpectator() || !commandDown()) return -1;
        if (event.button() != InputConstants.MOUSE_BUTTON_LEFT && event.button() != InputConstants.MOUSE_BUTTON_RIGHT)
            return -1;
        for (var slot : menu.slots) {
            if (slot.index >= menu.getRowCount() * 9) break;
            if ((rows & (1L << slot.index)) != 0 && slot.hasItem()
                    && event.x() >= leftPos + slot.x && event.x() < leftPos + slot.x + 16
                    && event.y() >= topPos + slot.y && event.y() < topPos + slot.y + 16)
                return slot.index;
        }
        return -1;
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        insertPress = null;
        int target = insertTarget(event);
        if (target >= 0) {
            if (search.isFocused()) {
                search.saveLocalHistory();
                setFocused(null);
            }
            insertPress = new Press(target, event.button(), menu.getStateId(),
                    menu.getCarried().copy(), menu.getSlot(target).getItem().copy());
            return true; // no ordinary withdrawal should leak through this press, even when nothing can be inserted
        }
        if (!search.isMouseOver(event.x(), event.y())) {
            if (search.isFocused()) {
                search.saveLocalHistory();
                setFocused(null);
            }
        } else if (event.button() == InputConstants.MOUSE_BUTTON_RIGHT) {
            setFocused(search);
            search.clearSearch();
            return true;
        }
        boolean focused = search.isFocused();
        boolean handled = super.mouseClicked(event, doubleClick);
        if (!focused && search.isFocused()) search.saveLocalHistory();
        return handled;
    }

    @Override public boolean mouseReleased(MouseButtonEvent event) {
        var press = insertPress;
        if (press == null) return super.mouseReleased(event);
        insertPress = null;
        if (press.index() == insertTarget(event) && press.button() == event.button()
                && press.revision() == menu.getStateId()
                && net.minecraft.world.item.ItemStack.matches(menu.getCarried(), press.cursor())
                && net.minecraft.world.item.ItemStack.matches(menu.getSlot(press.index()).getItem(), press.row())) {
            if (press.cursor().isEmpty()) {
                if ((previewRows & (1L << press.index())) != 0) {
                    NativeScreens.modifiedInput(19, resultPreviewToken != 0 ? resultPreviewToken : insertToken, ++insertSequence, menu.getStateId(), press.index(), 8);
                }
            } else {
                int mode = event.button() == InputConstants.MOUSE_BUTTON_RIGHT ? 7 : 6;
                NativeScreens.modifiedInput(16, insertToken, ++insertSequence, menu.getStateId(), press.index(), mode);
            }
        }
        return true;
    }

    void enableWheel(long searchToken, long token, long samples) {
        if (open.token() == searchToken && token > 0 && samples != 0 && wheelToken == 0 && insertToken == 0) {
            wheelToken = token;
            wheelSamples = samples;
        }
    }

    // Keep separate physical notches in order, rather than replacing a pending
    // world-tick action. Inventory deltas, not a guessed resource count from the
    // client, release the next one. A declined gesture is never retried.
    private void drainWheel() {
        if (minecraft.player == null || minecraft.player.containerMenu != menu || minecraft.player.isSpectator()) {
            notches.clear();
            return;
        }
        int revision = menu.getStateId();
        if (sentRevision == revision && waitTicks != 0) return;
        while (!notches.isEmpty()) {
            var next = notches.removeFirst();
            var item = menu.getSlot(next.slot()).getItem();
            if (item.isEmpty() || !net.minecraft.world.item.ItemStack.isSameItemSameComponents(item, next.sample()))
                continue; // the old row or physical slot now contains a different resource
            NativeScreens.modifiedInput(13, wheelToken, ++wheelSequence, revision, next.slot(), next.mode());
            sentRevision = revision;
            waitTicks = 10;
            break;
        }
    }

    @Override public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
        double delta = horizontal != 0 ? horizontal : vertical;
        if (wheelToken != 0 && delta != 0 && minecraft.player != null
                && minecraft.player.containerMenu == menu && !minecraft.player.isSpectator()) {
            boolean shift = minecraft.hasShiftDown();
            boolean command = commandDown();
            for (var slot : menu.slots) {
                if (mx < leftPos + slot.x || mx >= leftPos + slot.x + 16
                        || my < topPos + slot.y || my >= topPos + slot.y + 16) continue;
                boolean inventory = slot.index >= menu.getRowCount() * 9;
                if (!inventory && (wheelSamples & (1L << slot.index)) == 0) break;
                // Fabric uses the real hovered inventory slot. On a grid result, conflicting
                // modifiers are ordinary scrolling, and Ctrl/Command works upwards only.
                int mode = shift && (inventory || !command) ? delta < 0 ? 3 : 4
                        : !inventory && !shift && command && delta > 0 ? 5 : 0;
                if (mode != 0 && slot.hasItem()) {
                    if (notches.size() < 32) {
                        notches.addLast(new Notch(slot.index, mode, slot.getItem().copyWithCount(1)));
                        drainWheel();
                    }
                    return true;
                }
                break;
            }
        }
        return super.mouseScrolled(mx,my,horizontal,vertical);
    }

    @Override public boolean keyPressed(KeyEvent event) {
        return search.capture(event) || super.keyPressed(event);
    }
}
