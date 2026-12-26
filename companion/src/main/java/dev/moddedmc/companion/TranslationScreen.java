package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.Random;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.renderer.item.TrackingItemStackRenderState;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.FontDescription;
import net.minecraft.network.chat.Style;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;

/** Client-side translation puzzle. The managed menu owns both inputs and the result. */
final class TranslationScreen extends NativeInventoryScreen {
    private static final String BASE = "alexscaves:textures/gui/spelunkery_table";
    private static final Identifier TABLET = Identifier.parse(BASE + "_tablet.png");
    private static final Identifier WIDGETS = Identifier.parse(BASE + "_widgets.png");
    private static final String LABEL = "alexscaves.container.spelunkery_table.";
    private static final Style GLYPHS = Style.EMPTY.withFont(
            new FontDescription.Resource(Identifier.withDefaultNamespace("alt")));
    private static final int PASS = 3, FAIL = 4;
    private static final int[][] HINTS = {{54,143}, {74,143}, {170,23}, {185,140}, {-15,15}, {35,142}};
    private final Random random = new Random();
    private final List<Word> words = new ArrayList<>();
    private List<String> source = List.of();
    private ItemStack tablet = ItemStack.EMPTY;
    private Word target;
    private int attempts, level, ticks, reveal, highlight;
    private boolean tutorial, dragged, dragging, submitted;
    private double lensX = 170, lensY = 130, mouseX, mouseY;

    private static final class Word {
        final int x, y;
        final String text;
        final Component[] glyphs, letters;
        boolean guessed;

        Word(String text, int x, int y) {
            this.text = text;
            this.x = x;
            this.y = y;
            letters = text.codePoints().mapToObj(c -> Component.literal(Character.toString(c)))
                    .toArray(Component[]::new);
            glyphs = new Component[letters.length];
            for (int i = 0; i < letters.length; i++) glyphs[i] = letters[i].copy().setStyle(GLYPHS);
        }
    }

    static boolean matches(NativeScreens.Layout layout) {
        return layout.texture() != null && layout.texture().resource().equals(BASE + ".png")
                && layout.width() == 208 && layout.height() == 256 && layout.controls() == ((1L << PASS) | (1L << FAIL));
    }

    TranslationScreen(ChestMenu menu, Inventory inventory, Component title, NativeScreens.Message open) {
        super(menu, inventory, title, open, open.layout().controls());
        tutorial = !open.state().text().isEmpty();
    }

    private boolean paper() { return menu.getSlot(1).hasItem(); }

    private List<String> load(ItemStack item) {
        String biome = item.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY)
                .copyTag().getStringOr("CaveBiome", "magnetic_caves");
        var id = Identifier.tryParse(biome);
        if (id == null || id.getPath().contains("..")) return List.of();
        var resources = minecraft.getResourceManager();
        for (var lang : List.of(minecraft.getLanguageManager().getSelected(), "en_us")) {
            var path = Identifier.tryParse("alexscaves:minigame/" + lang + "/" + id.getPath() + ".txt");
            if (path == null || resources.getResource(path).isEmpty()) continue;
            try (var reader = resources.openAsReader(path)) {
                return reader.lines().limit(1024).filter(line -> !line.isBlank() && line.length() <= 26).toList();
            } catch (IOException | java.io.UncheckedIOException ignored) {
                // A broken translation can still use the English word list.
            }
        }
        return List.of();
    }

    private void round() {
        words.clear();
        var pool = new ArrayList<>(source);
        Collections.shuffle(pool, random);
        // The original takes a probe word at the start of each row, then measures
        // the previous word when deciding whether another one will fit.
        int i = 0;
        for (int row = 0; row < 8 && i < pool.size(); row++) {
            int x = 0, width = pool.get(i++).length() * 6;
            while (x + width + 30 < 160 && i < pool.size()) {
                String text = pool.get(i++).toUpperCase(Locale.ROOT);
                width = text.length() * 6;
                words.add(new Word(text, 25 + x, 25 + row * 12));
                x += width;
            }
        }
        target = words.isEmpty() ? null : words.get(random.nextInt(words.size()));
        attempts = 5;
        reveal = 0;
    }

    @Override protected void containerTick() {
        super.containerTick();
        ticks++;
        var item = menu.getSlot(0).getItem();
        if (!ItemStack.matches(item, tablet)) {
            tablet = item.copy();
            submitted = false;
            level = 0;
            source = item.isEmpty() ? List.of() : load(item);
            round();
            if (!item.isEmpty()) {
                var state = new TrackingItemStackRenderState();
                minecraft.getItemModelResolver().updateForLiving(state, item, ItemDisplayContext.GUI, minecraft.player);
                highlight = 0xffffffff;
                if (state.getModelIdentity() instanceof List<?> parts) {
                    for (var part : parts) if (part instanceof Integer color) highlight = color | 0xff000000;
                }
            }
        }
        double dx = (dragging ? mouseX - 19 : 170) - lensX;
        double dy = (dragging ? mouseY - 19 : 130) - lensY;
        double scale = Math.min(1, (dragging ? 15 : 20) / Math.hypot(dx, dy));
        lensX += dx * scale;
        lensY += dy * scale;
        if (!submitted && reveal > 0 && ++reveal > 20) {
            if (attempts == 0) {
                submit(FAIL);
                onClose();
            } else if (level == 3) {
                tutorial = false;
                submit(PASS);
            } else round();
        }
    }

    private void submit(int action) {
        submitted = true;
        sendControl(action);
    }

    @Override public void onClose() {
        if (!submitted && paper() && !tablet.isEmpty() && level < 3 && words.stream().anyMatch(w -> w.guessed))
            submit(FAIL);
        super.onClose();
    }

    private void guess(Word word) {
        word.guessed = true;
        String sound;
        if (word == target) {
            sound = ++level == 3 ? "success_complete" : "success";
            reveal = 1;
        } else {
            sound = --attempts <= 1 ? "crack" : "attempt_fail";
            if (attempts == 0) reveal = 1;
        }
        var id = Identifier.parse("alexscaves:spelunkery_table_" + sound);
        minecraft.getSoundManager().play(SimpleSoundInstance.forUI(Holder.direct(SoundEvent.createVariableRangeEvent(id))));
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        double x = event.x() - leftPos, y = event.y() - topPos;
        if (event.button() == InputConstants.MOUSE_BUTTON_LEFT && !submitted && reveal == 0 && paper() && target != null) {
            for (var w : words) {
                if (!w.guessed && x >= w.x && x < w.x + w.text.length() * 6 && y >= w.y && y < w.y + 12) {
                    guess(w);
                    return true;
                }
            }
        }
        return super.mouseClicked(event, doubleClick);
    }

    @Override public boolean mouseDragged(MouseButtonEvent event, double dx, double dy) {
        mouseX = event.x() - leftPos;
        mouseY = event.y() - topPos;
        if (mouseX >= lensX && mouseX < lensX + 38 && mouseY >= lensY && mouseY < lensY + 38)
            dragged = dragging = true;
        return dragging || super.mouseDragged(event, dx, dy);
    }

    @Override public boolean mouseReleased(MouseButtonEvent event) {
        dragging = false;
        return super.mouseReleased(event);
    }

    private void widget(GuiGraphicsExtractor g, int x, int y, int u, int v, int w, int h) {
        g.blit(GuiPipeline.TEXTURED, WIDGETS, leftPos + x, topPos + y, u, v, w, h, 256, 256, -1);
    }

    @Override public void extractBackground(GuiGraphicsExtractor g) {
        float delta = g.partialTicks();
        super.extractBackground(g);
        if (paper()) widget(g, -80, 10, 176, 0, 80, 149);
        if (!tablet.isEmpty()) {
            g.blit(GuiPipeline.TEXTURED, TABLET, leftPos + 20, topPos + 19, 0, attempts <= 1 ? 121 : 0,
                    168, 120, 256, 256, -1);
        }
        for (int i = 0; i < level; i++) widget(g, 92 + 15 * i, 143, 0, 0, 13, 14);
        if (tablet.isEmpty()) return;
        if (target == null) {
            centered(g, Component.translatable(LABEL + "bad_tablet"), 104, 52, 0xff404040);
            return;
        }
        if (paper()) {
            centered(g, Component.translatable(LABEL + "find"), -38, 20, 0xff99876c);
            centered(g, Component.literal(target.text), -38, 35, highlight);
            centered(g, Component.translatable(LABEL + "attempts"), -38, 60, 0xff99876c);
            for (int i = 0; i < Math.min(4, attempts); i++) widget(g, -48 + 4 * i, 70, 0, 52, 3, 14);
            if (attempts == 5) widget(g, -54, 70, 3, 52, 27, 14);
        }
        float blend = Math.clamp((reveal - 1 + delta) * 0.165f, 0, 1);
        for (var word : words) {
            int dark = word.guessed ? 0x404040 : 0xbfbfbf;
            draw(g, word, word.glyphs, dark, 1 - blend);
            draw(g, word, word.letters, word == target ? highlight : 0xbfbfbf, blend);
        }
    }

    private void draw(GuiGraphicsExtractor g, Word word, Component[] chars, int color, float alpha) {
        if (alpha < 0.004f) return;
        int argb = (int) (alpha * 255) << 24 | (color & 0xffffff);
        for (int i = 0; i < chars.length; i++)
            g.text(font, chars[i], leftPos + word.x + 6 * i, topPos + word.y, argb, false);
    }

    private void centered(GuiGraphicsExtractor g, Component text, int x, int y, int color) {
        g.text(font, text, leftPos + x - font.width(text) / 2, topPos + y, color, false);
    }

    @Override protected void extractLabels(GuiGraphicsExtractor g) {}

    // The magnifying glass sits above the slots and the carried item.
    @Override public void extractRenderState(GuiGraphicsExtractor g) {
        super.extractRenderState(g);
        int x = (int) lensX, y = (int) lensY;
        widget(g, x, y, 0, 14, 38, 38);
        if (paper()) {
            g.enableScissor(leftPos + x + 5, topPos + y + 6, leftPos + x + 32, topPos + y + 32);
            try {
                for (var word : words) if (word.guessed)
                    draw(g, word, word.letters, highlight, (float) (0.5 + 0.2 * Math.sin(ticks * 0.1)));
            } finally { g.disableScissor(); }
        }
        if (tutorial) hint(g, g.mouseX(), g.mouseY());
    }

    private void hint(GuiGraphicsExtractor g, int mx, int my) {
        int step = tablet.isEmpty() ? 0 : !paper() ? 1 : attempts == 5 && level == 0 ? 2
                : !dragged ? 3 : level == 0 ? 4 : 5;
        int x = HINTS[step][0], y = HINTS[step][1];
        widget(g, x, y, ticks % 20 < 10 ? 0 : 7, 70, 7, 16);
        if (Math.abs(mx - leftPos - x - 4) > 9 || Math.abs(my - topPos - y - 8) > 10) return;
        var text = switch (step) {
            case 0 -> Component.translatable(LABEL + "slot_info_tablet_0", Component.translatable("item.alexscaves.cave_tablet"))
                    .append(" ").append(Component.translatable(LABEL + "slot_info_tablet_1"));
            case 1 -> Component.translatable(LABEL + "slot_info_paper", Component.translatable("item.minecraft.paper"));
            case 2 -> Component.translatable(LABEL + "translate");
            case 3 -> Component.translatable(LABEL + "glass");
            case 4 -> Component.translatable(LABEL + "guess_name");
            default -> Component.translatable(LABEL + (level == 2 ? "level" : "levels"), 3 - level,
                    Component.translatable("item.alexscaves.cave_codex"));
        };
        g.setTooltipForNextFrame(text, mx, my);
    }
}
