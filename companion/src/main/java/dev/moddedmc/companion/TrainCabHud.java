package dev.moddedmc.companion;

import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;

/** Create 6.0.10's instrument layout and easing, without redistributing its textures. */
public final class TrainCabHud {
    private static final Identifier WIDGETS = Identifier.fromNamespaceAndPath("create", "textures/gui/widgets.png");
    private static final int WIDTH = 182;
    private static final int POINTER = 0xffdfc06d;
    private static final int DIRECTION = 0xff9ed7cd;
    private static final int SPEED = 0xff73ba9c;
    private static boolean active;
    private static boolean originalWidgets;
    private static float oldSpeed, speed, oldThrottle, throttle, heading;

    private TrainCabHud() {}

    static void tick(Minecraft client, CompoundTag tag) {
        if (tag == null || client.player.isSpectator()) {
            active = false;
            return;
        }
        int segment = tag.getIntOr("create:cab_speed", -1);
        float ratio = tag.getFloatOr("create:cab_throttle", Float.NaN);
        float yaw = tag.getFloatOr("create:cab_heading", Float.NaN);
        if (segment < 0 || segment > 18 || !Float.isFinite(ratio) || ratio < 0 || ratio > 1
                || !Float.isFinite(yaw)) {
            active = false;
            return;
        }
        if (!active) {
            speed = 0;
            throttle = ratio;
            originalWidgets = client.getResourceManager().getResource(WIDGETS).isPresent();
        }
        oldSpeed = speed;
        oldThrottle = throttle;
        speed += 0.5f * (segment / 18.0f - speed);
        throttle += 0.75f * (ratio - throttle);
        heading = yaw;
        active = true;
    }

    public static void draw(GuiGraphicsExtractor g, float partialTick) {
        var client = Minecraft.getInstance();
        if (!active || client.gui.hud.isHidden() || PlayerActions.trainCabTag(client) == null) return;
        int x = g.guiWidth() / 2 - WIDTH / 2;
        int y = g.guiHeight() - 29;
        int fill = (int)(WIDTH * Mth.lerp(partialTick, oldSpeed, speed));
        int mask = (int)(WIDTH * (1 - Mth.lerp(partialTick, oldThrottle, throttle)));
        int tip = Math.max(1, WIDTH - mask);
        if (originalWidgets) {
            // The player may supply the released art in their own resource pack.
            blit(g, x - 2, y + 1, 0, 200, 186, 7);
            blit(g, x, y, 0, 190, WIDTH, 5);
            blit(g, x, y, 0, 185, fill, 5);
            blit(g, x + 77, y - 20, 77, 165, 28, 20);
            blit(g, x + WIDTH - mask, y, WIDTH - mask, 195, mask, 5);
            blit(g, x + tip - 3, y - 2, 0, 209, 6, 9);
        } else {
            // These hand-authored shapes remain usable without an asset download.
            g.fill(x - 2, y - 1, x + WIDTH + 2, y + 8, 0xff2b2924);
            g.fill(x, y, x + WIDTH, y + 5, 0xff4a4b42);
            if (fill > 0) g.fill(x, y + 1, x + fill, y + 4, SPEED);
            for (int i = 1; i < 18; i++) {
                int tick = x + WIDTH * i / 18;
                g.fill(tick, y + 5, tick + 1, y + (i % 3 == 0 ? 8 : 7), 0xffab9876);
            }
            g.fill(x + 77, y - 20, x + 105, y - 1, 0xff2b2924);
            g.fill(x + 79, y - 18, x + 103, y - 2, 0xff514b3d);
            g.fill(x + tip - 2, y - 2, x + tip + 2, y + 7, POINTER);
            g.fill(x + tip - 3, y - 2, x + tip + 3, y, POINTER);
        }

        boolean reverse = client.options.keyDown.isDown();
        int steering = (client.options.keyRight.isDown() ? 45 : 0) - (client.options.keyLeft.isDown() ? 45 : 0);
        float angle = Mth.wrapDegrees(heading - client.player.getYRot() + (reverse ? 180 : 0));
        if (Math.abs(angle) < 60) angle = 0;
        angle = Math.round((angle + (reverse ? -steering : steering)) / 22.5f) * 22.5f;
        var pose = g.pose();
        pose.pushMatrix();
        try {
            pose.translate(x + 91.0f, y - 9.0f);
            pose.rotate((float)Math.toRadians(angle));
            g.fill(-1, -5, 1, 5, DIRECTION);
            g.fill(-2, -4, 2, -1, DIRECTION);
            g.fill(-3, -2, 3, 0, DIRECTION);
        } finally {
            pose.popMatrix();
        }
    }

    private static void blit(GuiGraphicsExtractor g, int x, int y, int u, int v, int width, int height) {
        if (width > 0) g.blit(RenderPipelines.GUI_TEXTURED, WIDGETS, x, y, u, v, width, height, 256, 256, 0xffffffff);
    }
}
