package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.screens.inventory.ContainerScreen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.ChestMenu;

/** A native chest with a search field. The menu keeps all of its original slots and click rules. */
final class SearchScreen extends ContainerScreen {
    private final NativeScreens.Message open;
    private EditBox search;
    private String sent;
    private int sequence;
    private int delay;

    SearchScreen(ChestMenu menu, Inventory inventory, Component title, NativeScreens.Message open) {
        super(menu, inventory, title);
        this.open = open;
        sent = open.input();
    }

    @Override protected void init() {
        super.init();
        var value = search == null ? sent : search.getValue();
        boolean focused = search != null && search.isFocused();
        var hint = Component.translatable("gui.recipebook.search_hint");
        search = addRenderableWidget(new EditBox(font, leftPos + 7, topPos + 3, imageWidth - 14, 13, hint));
        search.setMaxLength(open.limit());
        search.setHint(hint);
        search.setValue(value);
        search.setResponder(ignored -> delay = 3);
        if (focused) setFocused(search);
    }

    @Override protected void extractLabels(GuiGraphicsExtractor graphics, int mx, int my) {
        graphics.text(font, font.plainSubstrByWidth(title.getString(), imageWidth - 16),
                inventoryLabelX, inventoryLabelY, 0xff404040, false);
    }

    private void submit() {
        delay = 0;
        if (sent.equals(search.getValue())) return;
        sent = search.getValue();
        NativeScreens.submit(open.token(), ++sequence, sent);
    }

    @Override protected void containerTick() {
        super.containerTick();
        if (delay > 0 && --delay == 0) submit();
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        if (!search.isMouseOver(event.x(), event.y())) {
            if (search.isFocused()) setFocused(null);
        } else if (event.button() == InputConstants.MOUSE_BUTTON_RIGHT) {
            setFocused(search);
            search.setValue("");
            submit();
            return true;
        }
        return super.mouseClicked(event, doubleClick);
    }

    @Override public boolean keyPressed(KeyEvent event) {
        if (!search.isFocused() || event.isEscape()) return super.keyPressed(event);
        // Typing an inventory binding or a hotbar number must never click the slot under the pointer.
        if (event.key() == InputConstants.KEY_RETURN || event.key() == InputConstants.KEY_NUMPADENTER) {
            submit();
        } else {
            search.keyPressed(event);
        }
        return true;
    }
}
