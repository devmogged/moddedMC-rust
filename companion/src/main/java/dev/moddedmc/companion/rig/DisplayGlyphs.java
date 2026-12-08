package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.world.item.ItemStack;

/** Bounded, double-sided luminous glyphs in an item display's local space. */
final class DisplayGlyphs {
    private DisplayGlyphs() {}

    record Glyph(String text, float x, float y, float z, float scale, float height,
                 float roll, int bright, int dark) {}

    static List<Glyph> read(ItemStack stack) {
        var data = stack.get(DataComponents.CUSTOM_DATA);
        return data == null ? List.of() : parse(data.copyTag());
    }

    static List<Glyph> parse(CompoundTag data) {
        var entries = data.getListOrEmpty("moddedmc:display_glyphs");
        if (entries.size() > 16) return List.of();
        var glyphs = new ArrayList<Glyph>();
        for (int i = 0; i < entries.size(); i++) {
            var e = entries.getCompoundOrEmpty(i);
            String text = e.getStringOr("text", "");
            float x = e.getFloatOr("x", Float.NaN), y = e.getFloatOr("y", Float.NaN);
            float z = e.getFloatOr("z", Float.NaN), scale = e.getFloatOr("scale", Float.NaN);
            float height = e.getFloatOr("height", Float.NaN), roll = e.getFloatOr("roll", 0);
            int bright = e.getIntOr("bright", -1), dark = e.getIntOr("dark", -1);
            if (text.isEmpty() || text.length() > 16 || text.codePointCount(0, text.length()) > 8
                    || text.codePoints().anyMatch(Character::isISOControl)
                    || !bounded(x, 4) || !bounded(y, 4) || !bounded(z, 4)
                    || !bounded(scale, .5f) || scale <= 0 || !bounded(height, 16)
                    || !bounded(roll, 360) || bright < 0 || bright > 0xffffff
                    || dark < 0 || dark > 0xffffff) return List.of();
            glyphs.add(new Glyph(text, x, y, z, scale, height, roll, bright, dark));
        }
        return List.copyOf(glyphs);
    }

    private static boolean bounded(float value, float limit) {
        return Float.isFinite(value) && Math.abs(value) <= limit;
    }

    static int mix(int a, int b, float fraction) {
        int r = 0;
        for (int shift = 0; shift <= 16; shift += 8) {
            int x = a >> shift & 255, y = b >> shift & 255;
            r |= Math.round(x + (y - x) * fraction) << shift;
        }
        return r;
    }

    static void submit(List<Glyph> glyphs, PoseStack pose, SubmitNodeCollector collector, double age) {
        if (glyphs.isEmpty()) return;
        Font font = Minecraft.getInstance().font;
        for (var g : glyphs) {
            pose.pushPose();
            pose.translate(g.x(), g.y(), g.z());
            if (g.roll() != 0) pose.rotate(Axis.ZP.rotationDegrees(g.roll()));
            pose.scale(g.scale(), -g.scale(), g.scale());
            float x = -(font.width(g.text()) - .5f) / 2;
            float y = -g.height();
            float flicker = (float) ((Math.sin(age * 12.9898 + g.x() * 78.233) + 1) * .125);
            draw(g.text(), pose, collector, x, y, mix(g.bright(), g.dark(), flicker));
            pose.pushPose();
            pose.translate(0, 0, -1 / 16f);
            draw(g.text(), pose, collector, x + .5f, y + .5f, g.dark());
            pose.popPose();
            pose.scale(-1, 1, 1);
            draw(g.text(), pose, collector, x, y, g.dark());
            pose.translate(0, 0, -1 / 16f);
            draw(g.text(), pose, collector, x - .5f, y + .5f, mix(g.dark(), 0, .35f));
            pose.popPose();
        }
    }

    private static void draw(String text, PoseStack pose, SubmitNodeCollector collector,
                             float x, float y, int color) {
        collector.submitText(pose, x, y, Component.literal(text).getVisualOrderText(), false,
                Font.DisplayMode.NORMAL, 0xF000F0, 0xff000000 | color, 0, 0);
    }
}
