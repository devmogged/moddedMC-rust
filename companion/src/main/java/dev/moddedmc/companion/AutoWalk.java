package dev.moddedmc.companion;

import java.util.Properties;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.resources.language.I18n;
import net.minecraft.world.entity.ai.attributes.Attributes;

/** Quark's client-side Walk Automatically action. */
public final class AutoWalk {
    static final String ACTION = "quark:auto_walk";

    private static KeyMapping key;
    private static boolean walking;
    private static boolean wasDown;
    private static boolean previousAutoJump;
    private static boolean drawHud;
    private static int hudHeight;

    private AutoWalk() {}

    static void bind(KeyMapping mapping, Properties settings) {
        key = mapping;
        drawHud = !"false".equalsIgnoreCase(settings.getProperty(ACTION + ".drawHud"));
        try {
            hudHeight = Integer.parseInt(settings.getProperty(ACTION + ".hudHeight", "10"));
        } catch (NumberFormatException invalid) {
            hudHeight = 10;
        }
    }

    static void clear(Minecraft client) {
        stop(client);
        wasDown = false;
        key = null;
    }

    private static void stop(Minecraft client) {
        if (walking) client.options.autoJump().set(previousAutoJump);
        walking = false;
    }

    public static boolean forward(boolean manualForward) {
        if (key == null) return false;
        var client = Minecraft.getInstance();
        if (client.player == null || client.getConnection() == null) {
            stop(client);
            return false;
        }

        boolean clicked = key.consumeClick();
        while (key.consumeClick()) {}
        boolean down = key.isDown();
        boolean pressed = !wasDown && (down || clicked);
        wasDown = down;
        if (manualForward) {
            stop(client);
        } else if (pressed && client.gui.screen() == null) {
            if (walking) {
                stop(client);
            } else {
                var stepHeight = client.player.getAttribute(Attributes.STEP_HEIGHT);
                if (stepHeight == null) return false;
                walking = true;
                previousAutoJump = client.options.autoJump().get();
                if (stepHeight.getValue() < 1) client.options.autoJump().set(true);
            }
        }
        return walking;
    }

    public static void drawHud(GuiGraphicsExtractor graphics) {
        if (!walking || !drawHud) return;
        var client = Minecraft.getInstance();
        if (client.gui.hud.isHidden()) return;
        String label = I18n.get("quark.misc.autowalking");
        boolean even = System.nanoTime() / 500_000_000L % 2 == 0;
        String text = even ? "OoO " + label + " oOo" : "oOo " + label + " OoO";
        int x = (graphics.guiWidth() - client.font.width("OoO" + label + "oOo")) / 2;
        graphics.text(client.font, text, x, hudHeight, 0xffffffff, true);
    }
}
