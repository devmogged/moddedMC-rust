package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.model.geom.builders.CubeDefinition;
import net.minecraft.client.model.geom.builders.CubeDeformation;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.component.DataComponentGetter;
import net.minecraft.resources.Identifier;
import net.minecraft.util.CommonColors;
import net.minecraft.world.level.block.entity.BannerPatternLayers;

import java.util.ArrayList;
import java.util.EnumSet;
import java.util.LinkedHashMap;
import java.util.Map;

final class LayeredModel {
    private LayeredModel() {}

    static ModelPart bake(JsonObject model) {
        var size = numbers(model, "size", 2, 1024, null);
        for (float dim : size) {
            if (dim < 1 || dim != (int) dim) throw new IllegalArgumentException("invalid texture size");
        }
        return part(model.getAsJsonObject("root"), (int) size[0], (int) size[1], 0, new int[1]);
    }

    private static ModelPart part(JsonObject json, int width, int height, int depth, int[] cost) {
        if (depth > 12 || ++cost[0] > 512) throw new IllegalArgumentException("model layer is too complex");
        var cubes = new ArrayList<ModelPart.Cube>();
        if (json.has("cubes")) for (var element : json.getAsJsonArray("cubes")) {
            if (++cost[0] > 512) throw new IllegalArgumentException("model layer is too complex");
            var cube = element.getAsJsonObject();
            var p = numbers(cube, "origin", 3, 256, null);
            var s = numbers(cube, "size", 3, 256, null);
            var g = numbers(cube, "grow", 3, 64, null);
            var uv = numbers(cube, "uv", 2, 1024, null);
            var scale = numbers(cube, "uv_scale", 2, 16, new float[]{1, 1});
            if (scale[0] <= 0 || scale[1] <= 0) {
                throw new IllegalArgumentException("invalid cube UV scale");
            }
            var faces = EnumSet.allOf(Direction.class);
            if (cube.has("faces")) {
                faces.clear();
                for (var face : cube.getAsJsonArray("faces")) {
                    var direction = Direction.byName(face.getAsString());
                    if (direction == null) throw new IllegalArgumentException("unknown cube face");
                    faces.add(direction);
                }
            }
            boolean mirror = cube.has("mirror") && cube.get("mirror").getAsBoolean();
            cubes.add(new CubeDefinition(null, uv[0], uv[1], p[0], p[1], p[2], s[0], s[1], s[2],
                    new CubeDeformation(g[0], g[1], g[2]), mirror, scale[0], scale[1], faces).bake(width, height));
        }
        var children = new LinkedHashMap<String, ModelPart>();
        if (json.has("children")) {
            for (var entry : json.getAsJsonObject("children").entrySet()) {
                children.put(entry.getKey(), part(entry.getValue().getAsJsonObject(), width, height, depth + 1, cost));
            }
        }
        var part = new ModelPart(cubes, children);
        if (json.has("pose")) {
            var p = numbers(json, "pose", 9, 256, null);
            var pose = new PartPose(p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8]);
            part.setInitialPose(pose);
            part.loadPose(pose);
        }
        return part;
    }

    private static float[] numbers(JsonObject json, String key, int count, float max, float[] fallback) {
        if (fallback != null && !json.has(key)) return fallback;
        var values = json.getAsJsonArray(key);
        if (values.size() != count) throw new IllegalArgumentException("invalid " + key);
        var numbers = new float[count];
        for (int i = 0; i < count; i++) {
            float value = values.get(i).getAsFloat();
            if (!Float.isFinite(value) || Math.abs(value) > max) throw new IllegalArgumentException("invalid " + key);
            numbers[i] = value;
        }
        return numbers;
    }

    static Identifier texture(JsonObject json, String key) {
        if (!json.has(key)) return null;
        return texture(json.get(key).getAsString());
    }

    private static Identifier texture(String name) {
        var id = Identifier.parse(name);
        if (!id.getPath().startsWith("textures/") || !id.getPath().endsWith(".png")) {
            throw new IllegalArgumentException("invalid layer texture: " + name);
        }
        return id;
    }

    record Surfaces(Identifier plain, Identifier painted, Identifier base, Map<String, Identifier> patterns) {
        static Surfaces read(JsonObject json) {
            var patterns = new LinkedHashMap<String, Identifier>();
            if (json.has("patterns")) {
                var entries = json.getAsJsonObject("patterns");
                if (entries.size() > 256) throw new IllegalArgumentException("too many pattern textures");
                entries.entrySet().forEach(entry -> patterns.put(entry.getKey(), texture(entry.getValue().getAsString())));
            }
            var plain = texture(json, "plain");
            if (plain == null) throw new IllegalArgumentException("missing plain texture");
            return new Surfaces(plain, texture(json, "painted"), texture(json, "base"), Map.copyOf(patterns));
        }

        void submit(ModelPart part, boolean patternPart, DataComponentGetter stack, PoseStack pose,
                    SubmitNodeCollector collector, int light, int overlay) {
            var color = stack.get(DataComponents.BASE_COLOR);
            var surface = color != null && painted != null ? painted : plain;
            submitTexture(part, pose, collector, light, overlay, surface, -1, 0);
            if (!patternPart) return;
            if (color != null && base != null) {
                submitTexture(part, pose, collector, light, overlay, base, CommonColors.TEXTURE_TINT_COLORS.pick(color), 2);
            }
            int order = 3;
            for (var layer : stack.getOrDefault(DataComponents.BANNER_PATTERNS, BannerPatternLayers.EMPTY).layers()) {
                var key = layer.pattern().unwrapKey().orElse(null);
                var mask = key == null ? null : patterns.get(key.identifier().getPath());
                if (mask == null) continue;
                submitTexture(part, pose, collector, light, overlay, mask, CommonColors.TEXTURE_TINT_COLORS.pick(layer.color()), order++);
                if (order == 20) break;
            }
        }

        private static void submitTexture(ModelPart part, PoseStack pose, SubmitNodeCollector collector,
                                          int light, int overlay, Identifier texture, int color, int order) {
            collector.order(order).submitModelPart(part, pose, RenderTypes.entityTranslucent(texture),
                    light, overlay, null, color, 0);
        }
    }
}
