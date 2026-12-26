package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import java.util.function.Consumer;
import java.util.function.Supplier;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.network.chat.Component;

/** Debounced server search shared by the chest fallback and the catalogue panel. */
public final class CatalogueSearch extends EditBox {
    private static Supplier<String> viewerText;
    private static Consumer<String> updateViewer;
    private static boolean shareViewerText;
    private boolean linked;
    private boolean digitsOnly;
    private final long token;
    private final GridHistory.LocalQueries localHistory;
    private String sent;
    private int sequence;
    private int delay;

    CatalogueSearch(Font font, int x, int y, int width, int height, NativeScreens.Message open,
            CatalogueSearch previous) {
        super(font, x, y, width, height, Component.translatable("gui.recipebook.search_hint"));
        token = open.token();
        localHistory = previous != null && previous.token == token
                ? previous.localHistory : new GridHistory.LocalQueries();
        sent = previous == null ? open.input() : previous.sent;
        sequence = previous == null ? 0 : previous.sequence;
        delay = previous == null ? 0 : previous.delay;
        setMaxLength(open.limit());
        setHint(Component.translatable("gui.recipebook.search_hint"));
        setValue(previous == null ? sent : previous.getValue());
        setResponder(value -> {
            delay = 3;
            if (linked && updateViewer != null) updateViewer.accept(value);
        });
    }

    static void viewer(Supplier<String> read, Consumer<String> write) {
        viewerText = read;
        updateViewer = write;
        shareViewerText = false;
    }

    static boolean hasViewer() { return viewerText != null; }

    void numbersOnly() {
        digitsOnly = true;
        setHint(Component.empty());
        setTextColor(0xffffffff);
    }

    @Override public void insertText(String value) {
        if (!digitsOnly || value.chars().allMatch(c -> c >= '0' && c <= '9')) super.insertText(value);
    }

    // A server-supplied button state alone must never submit a private viewer search.
    static void shareViewerText(boolean allow) { shareViewerText = allow; }

    void linkViewer(boolean enabled, boolean opening) {
        if (opening && enabled && shareViewerText && viewerText != null) setValue(viewerText.get());
        linked = enabled;
    }

    public void submit() {
        delay = 0;
        if (sent.equals(getValue())) return;
        sent = getValue();
        NativeScreens.submit(token, ++sequence, sent);
    }

    public void clearSearch() {
        setValue("");
        submit();
    }

    void tickSearch() {
        if (delay > 0 && --delay == 0) submit();
    }

    private boolean localHistoryActive() {
        return !digitsOnly && GridHistory.active();
    }

    void saveLocalHistory() {
        if (localHistoryActive()) localHistory.save(getValue());
    }

    public boolean capture(KeyEvent event) {
        if (!isFocused()) return false;
        if (event.isEscape()) {
            saveLocalHistory();
            return false;
        }
        // Typing an inventory binding or a hotbar number must never click the slot under the pointer.
        if (localHistoryActive() && (event.key() == InputConstants.KEY_UP || event.key() == InputConstants.KEY_DOWN)) {
            setValue(event.key() == InputConstants.KEY_UP ? localHistory.older() : localHistory.newer());
            submit();
        } else if (event.key() == InputConstants.KEY_RETURN || event.key() == InputConstants.KEY_NUMPADENTER) {
            saveLocalHistory();
            submit();
        } else {
            keyPressed(event);
        }
        return true;
    }
}
