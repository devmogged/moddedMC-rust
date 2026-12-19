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
    private CatalogueSearch search;
    private final boolean statusTitle;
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
        graphics.text(font, font.plainSubstrByWidth(getTitle().getString(), imageWidth - 16),
                inventoryLabelX, inventoryLabelY, 0xff404040, false);
    }

    @Override protected void containerTick() {
        super.containerTick();
        search.tickSearch();
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        if (!search.isMouseOver(event.x(), event.y())) {
            if (search.isFocused()) setFocused(null);
        } else if (event.button() == InputConstants.MOUSE_BUTTON_RIGHT) {
            setFocused(search);
            search.clearSearch();
            return true;
        }
        return super.mouseClicked(event, doubleClick);
    }

    @Override public boolean keyPressed(KeyEvent event) {
        return search.capture(event) || super.keyPressed(event);
    }
}
