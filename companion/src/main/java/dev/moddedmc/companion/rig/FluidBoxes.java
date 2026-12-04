package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.BiomeColors;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.core.component.DataComponents;
import net.minecraft.data.AtlasIds;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtOps;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.RegistryOps;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.item.alchemy.PotionContents;

/** Bounded, server-described fluid volumes in the local item-display transform.
 *  Sprites are sampled from the block atlas, retaining its live texture animation. */
public final class FluidBoxes {
    private static final RigFrame HIDDEN = (pose, collector, camera) -> {};
    private FluidBoxes() {}

    public record Segment(TextureAtlasSprite sprite, float x0, float x1, int color, int light) {}
    public record Frame(float height, float depth, List<Segment> segments) implements RigFrame {
        @Override public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            for (var segment : segments) {
                var s = segment.sprite();
                collector.submitCustomGeometry(pose, RenderTypes.entityTranslucent(s.atlasLocation()),
                    (matrix, out) -> {
                        float a = segment.x0(), b = segment.x1(), d = depth, h = height;
                        // The visible still surface and the four side faces of the volume.
                        quad(matrix, out, segment, 0, 1, 0, a,h,-d, a,h,d, b,h,d, b,h,-d);
                        quad(matrix, out, segment, 0, 0,-1, a,0,-d, a,h,-d, b,h,-d, b,0,-d);
                        quad(matrix, out, segment, 0, 0, 1, b,0,d, b,h,d, a,h,d, a,0,d);
                        quad(matrix, out, segment,-1, 0, 0, a,0,d, a,h,d, a,h,-d, a,0,-d);
                        quad(matrix, out, segment, 1, 0, 0, b,0,-d, b,h,-d, b,h,d, b,0,d);
                    });
            }
        }
    }

    private static void quad(PoseStack.Pose pose, VertexConsumer out, Segment s,
            float nx, float ny, float nz, float... points) {
        for (int i = 0; i < 12; i += 3) {
            float x = points[i], y = points[i+1], z = points[i+2];
            float u = nx == 0 ? x + 0.5f : z + 0.5f;
            float v = ny == 0 ? 1 - y : z + 0.5f;
            out.addVertex(pose, x, y, z)
                .setColor(s.color() >> 16 & 255, s.color() >> 8 & 255, s.color() & 255, 255)
                .setUv(s.sprite().getU(u), s.sprite().getV(v))
                .setOverlay(OverlayTexture.NO_OVERLAY).setLight(s.light()).setNormal(pose, nx, ny, nz);
        }
    }

    public static RigFrame extract(ItemDisplay display, int light) {
        var state = display.itemRenderState();
        if (state == null) return null;
        var data = state.itemStack().get(DataComponents.CUSTOM_DATA);
        if (data == null) return null;
        CompoundTag box = data.copyTag().getCompound("moddedmc:fluid_box").orElse(null);
        if (box == null) return null;
        float height = box.getFloatOr("height", 0), depth = box.getFloatOr("depth", 0);
        if (!Float.isFinite(height) || height <= 0 || height > 1 ||
                !Float.isFinite(depth) || depth <= 0 || depth > 0.5f) return HIDDEN;
        var tags = box.getListOrEmpty("segments");
        if (tags.isEmpty() || tags.size() > 16) return HIDDEN;
        var mc = Minecraft.getInstance();
        var atlas = mc.getAtlasManager().getAtlasOrThrow(AtlasIds.BLOCKS);
        var segments = new ArrayList<Segment>();
        float previous = -0.5f;
        for (var tag : tags) {
            if (!(tag instanceof CompoundTag segment)) return HIDDEN;
            float a = segment.getFloatOr("x0", Float.NaN), b = segment.getFloatOr("x1", Float.NaN);
            if (!Float.isFinite(a) || !Float.isFinite(b) || a < previous || b <= a || b > 0.5f)
                return HIDDEN;
            previous = b;
            var id = Identifier.tryParse(segment.getStringOr("sprite", ""));
            if (id == null) return HIDDEN;
            var sprite = atlas.getSprite(id);
            if (sprite == atlas.missingSprite()) continue;
            int color = segment.getIntOr("color", 0xffffff) & 0xffffff;
            if (segment.getBooleanOr("water_tint", false) && mc.level != null)
                color = BiomeColors.getAverageWaterColor(mc.level, display.blockPosition());
            if (mc.level != null && segment.get("potion_contents") != null) {
                var ops = RegistryOps.create(NbtOps.INSTANCE, mc.level.registryAccess());
                color = segment.read("potion_contents", PotionContents.CODEC, ops)
                    .orElse(PotionContents.EMPTY).getColor();
            }
            int packed = segment.getBooleanOr("emissive", false) ? (light & 0xf00000) | 0xf0 : light;
            segments.add(new Segment(sprite, a, b, color, packed));
        }
        return segments.isEmpty() ? HIDDEN : new Frame(height, depth, List.copyOf(segments));
    }
}
