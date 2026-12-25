package dev.moddedmc.companion;

import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.ChatFormatting;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import com.mojang.blaze3d.platform.InputConstants;

/** Pack-styled hold/release numeric board. Selection remains local until release. */
final class RangeBoardScreen extends Screen {
    private final Identifier id;
    private final StandaloneLayout layout;
    private final ChassisRangePreview terrain = new ChassisRangePreview();
    private RangeBoard board;
    private String token;
    private int row, index, left, top, barX, barWidth, panelWidth, labelWidth, ticks, soundCooldown;
    private double naturalBarWidth;
    private int warpX = Integer.MIN_VALUE, warpY = Integer.MIN_VALUE;
    private boolean finished;

    RangeBoardScreen(Identifier id, StandaloneLayout layout, RangeBoard board, String token) {
        super(Component.literal(board.title()));
        this.id = id;
        this.layout = layout;
        this.board = board;
        this.token = token;
        row = board.row();
        index = board.initial();
    }

    // A repeated native use packet can replace the server session while the
    // first screen is opening. Keep the preview only for the same live board.
    boolean replaceToken(RangeBoard next, String token) {
        if (!board.pos().equals(next.pos()) || board.face() != next.face()
                || board.min() != next.min() || board.max() != next.max() || board.step() != next.step()
                || board.row() != next.row() || board.value() != next.value()
                || !board.title().equals(next.title()) || !board.rows().equals(next.rows())) return false;
        board = next;
        this.token = token;
        return true;
    }

    @Override protected void init() {
        labelWidth = board.rows().stream().mapToInt(label -> font.width(rowLabel(label))).max().orElse(0);
        naturalBarWidth = (board.last() + 1.0) * (board.last() > 128 ? 1 : 2) + 1
                + (board.last() / board.milestone() + 1.0) * 4;
        int available = Math.max(1, width - labelWidth - 40);
        barWidth = (int)Math.min(available, naturalBarWidth);
        panelWidth = labelWidth + 14 + barWidth + 10;
        left = (width - panelWidth) / 2;
        top = (height - board.rows().size() * 11) / 2;
        barX = left + labelWidth + 18;
        moveCursor();
    }

    private int x(int i) {
        return barX + (int)Math.round((board.coordinate(i) + 1.5) / naturalBarWidth * barWidth);
    }
    private int y(int r) { return top + r * 11 + 5; }
    private void moveCursor() {
        var window = minecraft.getWindow();
        warpX = x(index);
        warpY = y(row);
        InputConstants.releaseMouse(window, warpX * (double)window.getScreenWidth() / width,
                warpY * (double)window.getScreenHeight() / height);
    }
    private boolean coarse() {
        return InputConstants.isKeyDown(InputConstants.KEY_LSHIFT)
                || InputConstants.isKeyDown(InputConstants.KEY_RSHIFT);
    }
    private void select(double mx, double my) {
        int nextRow = Math.clamp((int)Math.floor((my - top) / 11), 0, board.rows().size() - 1);
        double span = board.coordinate(board.last()) - board.coordinate(0);
        double fraction = span == 0 ? 0 : ((mx - barX) / barWidth * naturalBarWidth - 1.5 - board.coordinate(0)) / span;
        choose(nextRow, board.nearest(fraction, coarse()));
    }
    private void choose(int nextRow, int nextIndex) {
        boolean changed = row != nextRow || index != nextIndex;
        row = nextRow;
        index = nextIndex;
        if (changed && soundCooldown == 0 && layout.rangeSound() != null) {
            float pitch = 1.15f + .35f * index / Math.max(1, board.last());
            minecraft.getSoundManager().play(SimpleSoundInstance.forUI(
                    SoundEvent.createVariableRangeEvent(Identifier.parse(layout.rangeSound())), pitch, .25f));
            soundCooldown = 1;
        }
    }
    @Override public void mouseMoved(double mx, double my) {
        boolean warped = Math.abs(mx - warpX) <= 0.5 && Math.abs(my - warpY) <= 0.5;
        warpX = warpY = Integer.MIN_VALUE;
        if (!warped) select(mx, my);
    }
    @Override public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
        if (vertical == 0) return false;
        choose(row, board.advance(index, vertical > 0 ? 1 : -1, coarse()));
        moveCursor();
        return true;
    }
    @Override public boolean mouseReleased(MouseButtonEvent event) {
        if (!minecraft.options.keyUse.matchesMouse(event)) return super.mouseReleased(event);
        confirm();
        return true;
    }
    @Override public boolean keyReleased(KeyEvent event) {
        if (!minecraft.options.keyUse.matches(event)) return super.keyReleased(event);
        confirm();
        return true;
    }
    private void confirm() {
        if (finished) return;
        finished = true;
        String bulk = board.bulk() && minecraft.hasControlDown() ? " bulk" : "";
        PackScreens.click(token, board.action(), row + " " + board.at(index) + bulk);
        minecraft.gui.setScreen(null);
    }
    @Override public void onClose() {
        if (!finished) {
            finished = true;
            PackScreens.close(token);
        }
        super.onClose();
    }
    @Override public boolean isPauseScreen() { return false; }
    ChassisRangePreview.Selection terrain() {
        return finished || minecraft.level == null ? null
                : terrain.view(minecraft.level, board, board.at(index), minecraft.hasControlDown());
    }
    @Override public void tick() {
        ticks++;
        if (soundCooldown > 0) soundCooldown--;
        super.tick();
    }
    @Override public void extractBackground(GuiGraphicsExtractor graphics, int mx, int my, float delta) {}

    private void sprite(GuiGraphicsExtractor g, String key, int x, int y, int w, int h) {
        if (w <= 0 || h <= 0) return;
        var a = layout.atlases().get(key);
        g.blit(RenderPipelines.GUI_TEXTURED, Identifier.fromNamespaceAndPath(id.getNamespace(), a.texture()),
                x, y, a.u(), a.v(), w, h, a.width(), a.height(), a.sourceWidth(), a.sourceHeight(), 0xffffffff);
    }
    private void cropped(GuiGraphicsExtractor g, String key, int x, int y, int w, int h) {
        if (w <= 0 || h <= 0) return;
        var a = layout.atlases().get(key);
        g.blit(RenderPipelines.GUI_TEXTURED, Identifier.fromNamespaceAndPath(id.getNamespace(), a.texture()),
                x, y, a.u(), a.v(), w, h, Math.min(w, a.width()), Math.min(h, a.height()),
                a.sourceWidth(), a.sourceHeight(), 0xffffffff);
    }
    private void frame(GuiGraphicsExtractor g, int x, int y, int w, int h) {
        sprite(g, "frame_tl", x, y, 4, 4);
        sprite(g, "frame_tr", x + w - 4, y, 4, 4);
        sprite(g, "frame_bl", x, y + h - 4, 4, 4);
        sprite(g, "frame_br", x + w - 4, y + h - 4, 4, 4);
        sprite(g, "frame_top", x + 4, y, w - 8, 3);
        sprite(g, "frame_bottom", x + 4, y + h - 3, w - 8, 3);
        sprite(g, "frame_left", x, y + 4, 3, h - 8);
        sprite(g, "frame_right", x + w - 3, y + 4, 3, h - 8);
    }
    private void centered(GuiGraphicsExtractor g, Component text, int cx, int y, int color) {
        g.text(font, text, cx - font.width(text) / 2, y, color, false);
    }
    private Component rowLabel(String label) {
        return board.signed() || "%".equals(label) ? Component.literal(label).withStyle(ChatFormatting.BOLD)
                : Component.literal(label);
    }
    @Override public void extractRenderState(GuiGraphicsExtractor g, int mx, int my, float delta) {
        int height = board.rows().size() * 11;
        var hint = Component.translatableWithFallback("create.gui.value_settings.release_to_confirm",
                "Release %s to confirm", Component.keybind("key.use"));
        int textWidth = Math.max(font.width(hint), font.width(getTitle()));
        int outerWidth = (int)(Math.max(panelWidth + 13, textWidth + 10) * Math.clamp((ticks + delta) / 4f, 0f, 1f));
        int outerX = (width - outerWidth) / 2;
        sprite(g, "outer", outerX, top - 17, outerWidth, height + 33);
        if (outerWidth > textWidth) {
            centered(g, getTitle(), width / 2, top - 14, 0xffdddddd);
            centered(g, hint, width / 2, top + height + 6, 0xffdddddd);
        }
        sprite(g, "bar_bg", barX - 1, top, barWidth + 2, height - 1);
        for (int r = 0; r < board.rows().size(); r++) {
            int lineY = y(r) - 4;
            cropped(g, "label", left - 4, lineY - 1, labelWidth + 8, 11);
            g.text(font, rowLabel(board.rows().get(r)), left, lineY, 0xff442000, false);
            int tile = Math.max(1, layout.atlases().get("bar").width() - 1);
            for (int offset = 0; offset < barWidth; offset += tile)
                cropped(g, "bar", barX + offset, lineY, Math.min(tile, barWidth - offset), 8);
            // Visit just the same visible marks, not every skipped value on a huge board.
            long lastMark = board.last() / board.milestone();
            for (long ordinal = 0; ordinal <= lastMark;) {
                int mark = x((int)(ordinal * board.milestone()));
                sprite(g, "milestone", mark - 3, lineY, 7, 8);
                ordinal = board.nextVisibleMilestone(ordinal, mark + 5, this::x);
            }
        }
        frame(g, left - 7, top - 3, labelWidth + 14, height + 5);
        frame(g, barX - 4, top - 3, barWidth + 8, height + 5);
        if (ticks < 1) return;
        int cx = x(index), cy = y(row) - 7;
        var value = Component.literal(board.format(row, index));
        int cursorWidth = font.width(value) / 2 * 2 + 3;
        sprite(g, "cursor_left", cx - cursorWidth / 2 - 3, cy, 3, 14);
        cropped(g, "cursor", cx - cursorWidth / 2, cy, cursorWidth, 14);
        sprite(g, "cursor_right", cx - cursorWidth / 2 + cursorWidth, cy, 3, 14);
        centered(g, value, cx, cy + 3, 0xff442000);
        super.extractRenderState(g, mx, my, delta);
    }
}
