package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.ContainerScreen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.ChestMenu;

/** A native chest with a search field. The menu keeps all of its original slots and click rules. */
final class SearchScreen extends ContainerScreen {
    final NativeScreens.Message open;
    private CatalogueSearch search;

    SearchScreen(ChestMenu menu, Inventory inventory, Component title, NativeScreens.Message open) {
        super(menu, inventory, title);
        this.open = open;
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
        graphics.text(font, font.plainSubstrByWidth(title.getString(), imageWidth - 16),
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
