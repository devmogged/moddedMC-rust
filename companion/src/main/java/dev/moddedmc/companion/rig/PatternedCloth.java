package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.Sheets;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.util.CommonColors;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.item.BannerItem;
import net.minecraft.world.level.block.entity.BannerPatternLayers;

/** Patterned item-display cloth. Every layer shares the same segment edges. */
public final class PatternedCloth {
    private static final int STAFF_SEGMENTS = 8;
    private static final int SAIL_SEGMENTS = 4;
    private static final int MAX_PATTERNS = 16;
    private static final float SHEET = 64;
    private static final float FLAG_WIDTH = 20;
    private static final float FLAG_HEIGHT = 40;

    private PatternedCloth() {}

    record Point(float x, float y, float z, float u, float v) {}
    record Strip(Point topLeft, Point bottomLeft, Point bottomRight, Point topRight,
                 float nx, float ny, float nz, boolean reverse, float depth) {
        Strip(Point topLeft, Point bottomLeft, Point bottomRight, Point topRight) {
            this(topLeft, bottomLeft, bottomRight, topRight, 0, 0, 1, false, 0.001f);
        }
    }
    private record Layer(TextureAtlasSprite sprite, int rgb) {}

    public static RigFrame extract(ItemDisplay display, int light, float delta) {
        var state = display.itemRenderState();
        if (state == null || !(state.itemStack().getItem() instanceof BannerItem banner)) return null;
        var stack = state.itemStack();
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        var settings = custom == null ? null : custom.copyTag().getCompound("moddedmc:patterned_cloth").orElse(null);
        if (settings == null) return null;

        int stage = settings.getIntOr("stage", 0);
        int wind = settings.getIntOr("wind", 0);
        if (stage < 0 || stage > SAIL_SEGMENTS || wind < 0 || wind > 20) return null;
        boolean rain = settings.getBooleanOr("rain", false);
        String modelPath = settings.getStringOr("model", "");
        List<Strip> strips;
        if (modelPath.isEmpty()) {
            strips = stage == 0 ? staff(display.tickCount, delta, wind, rain) : sail(stage);
        } else {
            Identifier model = Identifier.tryParse(modelPath);
            if (model == null) return null;
            float yaw = settings.getFloatOr("wind_yaw", 0);
            if (!Float.isFinite(yaw) || Math.abs(yaw) > 360) return null;
            strips = ClothModels.strips(model, stage, (float) Math.toRadians(yaw),
                    staffBend(display.tickCount, delta, wind, rain));
            if (strips == null) return null;
        }

        var atlas = Minecraft.getInstance().getAtlasManager();
        var layers = new ArrayList<Layer>();
        layers.add(new Layer(atlas.get(Sheets.BANNER_BASE), 0xffffff));
        layers.add(new Layer(atlas.get(Sheets.BANNER_PATTERN_BASE), CommonColors.TEXTURE_TINT_COLORS.pick(banner.getColor())));
        var patterns = stack.getOrDefault(DataComponents.BANNER_PATTERNS, BannerPatternLayers.EMPTY).layers();
        for (int i = 0; i < Math.min(patterns.size(), MAX_PATTERNS); i++) {
            var pattern = patterns.get(i);
            layers.add(new Layer(atlas.get(Sheets.getBannerSprite(pattern.pattern())),
                    CommonColors.TEXTURE_TINT_COLORS.pick(pattern.color())));
        }
        return (pose, collector, camera) -> {
            for (int i = 0; i < layers.size(); i++) {
                var layer = layers.get(i);
                var texture = i == 0 ? RenderTypes.entityCutoutCull(layer.sprite().atlasLocation())
                        : RenderTypes.entityTranslucentCull(layer.sprite().atlasLocation());
                float layerOffset = i * 0.00015f;
                collector.order(i).submitCustomGeometry(pose, texture, (matrix, out) -> {
                    for (var strip : strips) {
                        face(matrix, out, strip, layer, layerOffset, light, false);
                        face(matrix, out, strip, layer, layerOffset, light, true);
                    }
                });
            }
        };
    }

    static float staffBend(int tick, float delta, int wind, boolean rain) {
        float weather = 0.5f + wind / 20f;
        float rate = (rain ? 0.55f : 0.25f) * weather;
        float angle = (rain ? 4.5f : 3f) * weather;
        double before = Math.sin((tick - 1) * (double) rate);
        double after = Math.sin(tick * (double) rate);
        return (float) Math.toRadians((before + delta * (after - before)) * angle);
    }

    private static List<Strip> staff(int tick, float delta, int wind, boolean rain) {
        var strips = new ArrayList<Strip>(STAFF_SEGMENTS);
        float bend = staffBend(tick, delta, wind, rain) / STAFF_SEGMENTS;
        float x = 0, z = 0, width = 0.7f / STAFF_SEGMENTS;
        for (int i = 0; i < STAFF_SEGMENTS; i++) {
            float endX = x + (float) Math.cos(i * bend) * width;
            float endZ = z + (float) Math.sin(i * bend) * width;
            float u0 = (float) i / STAFF_SEGMENTS, u1 = (float) (i + 1) / STAFF_SEGMENTS;
            strips.add(new Strip(new Point(x, 0.7f, z, u0, 0), new Point(x, -0.7f, z, u0, 1),
                    new Point(endX, -0.7f, endZ, u1, 1), new Point(endX, 0.7f, endZ, u1, 0)));
            x = endX;
            z = endZ;
        }
        return strips;
    }

    private static List<Strip> sail(int stage) {
        var strips = new ArrayList<Strip>(stage);
        for (int i = 0; i < stage; i++) {
            float top = (float) i / SAIL_SEGMENTS, bottom = (float) (i + 1) / SAIL_SEGMENTS;
            float y0 = 0.7f - 1.4f * top, y1 = 0.7f - 1.4f * bottom;
            float z0 = (float) Math.sin(Math.PI * top) * 0.14f;
            float z1 = (float) Math.sin(Math.PI * bottom) * 0.14f;
            strips.add(new Strip(new Point(-0.35f, y0, z0, 0, top), new Point(-0.35f, y1, z1, 0, bottom),
                    new Point(0.35f, y1, z1, 1, bottom), new Point(0.35f, y0, z0, 1, top)));
        }
        return strips;
    }

    private static void face(PoseStack.Pose pose, VertexConsumer vertices, Strip strip,
            Layer layer, float depth, int light, boolean back) {
        var a = strip.topLeft();
        var b = strip.bottomLeft();
        var c = strip.bottomRight();
        var d = strip.topRight();
        float sign = back ? -1 : 1;
        boolean reverse = back != strip.reverse();
        vertex(pose, vertices, a, layer, strip, depth, light, sign);
        vertex(pose, vertices, reverse ? d : b, layer, strip, depth, light, sign);
        vertex(pose, vertices, c, layer, strip, depth, light, sign);
        vertex(pose, vertices, reverse ? b : d, layer, strip, depth, light, sign);
    }

    private static void vertex(PoseStack.Pose pose, VertexConsumer vertices, Point p,
            Layer layer, Strip strip, float layerOffset, int light, float sign) {
        float u = sign > 0 ? 1 + p.u() * FLAG_WIDTH : 22 + (1 - p.u()) * FLAG_WIDTH;
        float v = 1 + p.v() * FLAG_HEIGHT;
        float depth = (strip.depth() + layerOffset) * sign;
        vertices.addVertex(pose, p.x() + strip.nx() * depth,
                        p.y() + strip.ny() * depth, p.z() + strip.nz() * depth)
                .setColor(layer.rgb() | 0xff000000)
                .setUv(layer.sprite().getU(u / SHEET), layer.sprite().getV(v / SHEET))
                .setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
                .setNormal(pose, strip.nx() * sign, strip.ny() * sign, strip.nz() * sign);
    }
}
