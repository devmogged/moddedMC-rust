package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.network.chat.Component;

/** Debounced server search shared by the chest fallback and the catalogue panel. */
final class CatalogueSearch extends EditBox {
    private final long token;
    private String sent;
    private int sequence;
    private int delay;

    CatalogueSearch(Font font, int x, int y, int width, int height, NativeScreens.Message open,
            CatalogueSearch previous) {
        super(font, x, y, width, height, Component.translatable("gui.recipebook.search_hint"));
        token = open.token();
        sent = previous == null ? open.input() : previous.sent;
        sequence = previous == null ? 0 : previous.sequence;
        delay = previous == null ? 0 : previous.delay;
        setMaxLength(open.limit());
        setHint(Component.translatable("gui.recipebook.search_hint"));
        setValue(previous == null ? sent : previous.getValue());
        setResponder(ignored -> delay = 3);
    }

    private void submit() {
        delay = 0;
        if (sent.equals(getValue())) return;
        sent = getValue();
        NativeScreens.submit(token, ++sequence, sent);
    }

    void clearSearch() {
        setValue("");
        submit();
    }

    void tickSearch() {
        if (delay > 0 && --delay == 0) submit();
    }

    boolean capture(KeyEvent event) {
        if (!isFocused() || event.isEscape()) return false;
        // Typing an inventory binding or a hotbar number must never click the slot under the pointer.
        if (event.key() == InputConstants.KEY_RETURN || event.key() == InputConstants.KEY_NUMPADENTER) {
            submit();
        } else {
            keyPressed(event);
        }
        return true;
    }
}
