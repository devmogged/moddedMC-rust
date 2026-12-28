package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import java.util.function.Consumer;
import java.util.function.Supplier;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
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
    private String sent;
    private int sequence;
    private int delay;

    // Only the physical chest fallback opts in. Native catalogue widgets retain
    // their existing geometry and all server text/token behavior.
    static final int PHYSICAL_MIN_WIDTH = 10;
    private static final int PHYSICAL_HEIGHT = 10;
    private static final int PHYSICAL_UNFOCUSED_COLOR = 0xffbbbbbb;
    private Font physicalFont;
    private int physicalMaxX;
    private int physicalY;
    private int physicalMaxWidth;
    private int physicalWidth;
    private long physicalFocusChanged;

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
        setResponder(value -> {
            delay = 3;
            if (linked && updateViewer != null) updateViewer.accept(value);
        });
    }

    // The release has a right-anchored outer field and an inset unbordered
    // EditBox. Retain the latter as the screen's actual focused widget so
    // the ordinary input and debounced submission path is not replaced.
    void physicalPresentation(Font font, int x, int y, int width) {
        physicalFont = font;
        physicalMaxX = x;
        physicalY = y;
        physicalMaxWidth = width;
        setBordered(false);
        setTextColor(PHYSICAL_UNFOCUSED_COLOR);
        setTextColorUneditable(PHYSICAL_UNFOCUSED_COLOR);
        setHint(Component.empty());
        resizePhysical(getValue().isEmpty() ? PHYSICAL_MIN_WIDTH : width);
    }

    public int physicalLeft() { return physicalMaxX + physicalMaxWidth - physicalWidth; }
    public int physicalRight() { return physicalMaxX + physicalMaxWidth; }

    public boolean physicalContains(double x, double y) {
        return x >= physicalLeft() && x < physicalRight()
                && y >= physicalY && y < physicalY + PHYSICAL_HEIGHT;
    }

    @Override public boolean isMouseOver(double mouseX, double mouseY) {
        return physicalFont != null ? physicalContains(mouseX, mouseY) : super.isMouseOver(mouseX, mouseY);
    }

    private void resizePhysical(int width) {
        physicalWidth = width;
        setX(physicalLeft() + 1);
        setY(physicalY + 1);
        setWidth(width - 6);
    }

    static final class PhysicalGeometry {
        static int widthAt(int maximum, boolean focused, long elapsedMillis) {
            float t = Math.clamp(elapsedMillis / 200f, 0f, 1f);
            float eased = t < 0.5f ? 4 * t * t * t : (float) (1 - Math.pow(-2 * t + 2, 3) / 2);
            return focused
                    ? (int) (PHYSICAL_MIN_WIDTH + (maximum - PHYSICAL_MIN_WIDTH) * eased)
                    : (int) (maximum - (maximum - PHYSICAL_MIN_WIDTH) * eased);
        }
    }

    @Override public void setFocused(boolean focused) {
        if (physicalFont != null && isFocused() != focused)
            physicalFocusChanged = System.currentTimeMillis();
        super.setFocused(focused);
        if (physicalFont != null)
            setTextColor(focused ? 0xffffffff : PHYSICAL_UNFOCUSED_COLOR);
    }

    @Override public void extractWidgetRenderState(GuiGraphicsExtractor graphics) {
        if (physicalFont != null) {
            if ((isFocused() && physicalWidth < physicalMaxWidth)
                    || (!isFocused() && getValue().isEmpty() && physicalWidth > PHYSICAL_MIN_WIDTH)) {
                resizePhysical(PhysicalGeometry.widthAt(physicalMaxWidth, isFocused(),
                        System.currentTimeMillis() - physicalFocusChanged));
            }
            graphics.fill(physicalLeft(), physicalY, physicalRight(), physicalY + PHYSICAL_HEIGHT, 0xff777777);
        }
        super.extractWidgetRenderState(graphics);
        if (physicalFont != null && getValue().isEmpty() && !isFocused()) {
            graphics.centeredText(physicalFont, Component.literal("\uD83D\uDD0D"),
                    getX() + getWidth() / 2 + 2, getY(), PHYSICAL_UNFOCUSED_COLOR);
        }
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

    public boolean capture(KeyEvent event) {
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
