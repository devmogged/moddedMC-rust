package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.minecraft.client.model.geom.ModelPart;

/** Optional juvenile adjustments to the baked root and its individual joints. */
record BabyBoneScales(ModelPart bone, float x, float y, float z, float dx, float dy, float dz) {
    static List<BabyBoneScales> parse(JsonObject model, ModelPart root, Map<String, ModelPart> bones,
                                      String scatterTemplate) {
        if (!model.has("baby_transform") && !model.has("baby_bone_scales")) return List.of();
        var scales = new ArrayList<BabyBoneScales>();
        if (model.has("baby_transform")) {
            if (scatterTemplate != null || !model.get("baby_transform").isJsonObject())
                throw new IllegalArgumentException("invalid baby transform or scattered model");
            var pose = model.getAsJsonObject("baby_transform");
            var delta = pose.get("translation");
            if (pose.size() != 2 || !pose.has("scale") || delta == null
                    || !delta.isJsonArray() || delta.getAsJsonArray().size() != 3)
                throw new IllegalArgumentException("baby transform requires a scale and translation");
            float scale = factor(pose.get("scale"));
            var t = delta.getAsJsonArray();
            // A source scale followed by translation moves the model by scale * translation.
            // ModelPart translates in sixteenths of a block before applying its own scale.
            scales.add(new BabyBoneScales(root, scale, scale, scale,
                    pixels(t.get(0), scale), pixels(t.get(1), scale), pixels(t.get(2), scale)));
        }
        if (!model.has("baby_bone_scales")) return List.copyOf(scales);
        var value = model.get("baby_bone_scales");
        if (!value.isJsonObject()) throw new IllegalArgumentException("baby bone scales must be an object");
        var entries = value.getAsJsonObject();
        if (entries.size() > bones.size()) throw new IllegalArgumentException("too many baby bones");
        for (var entry : entries.entrySet()) {
            // Generated scatter instances restore their own initial pose; do not silently drop this factor.
            if (entry.getKey().equals(scatterTemplate))
                throw new IllegalArgumentException("baby bone scales cannot target the scatter template");
            var bone = bones.get(entry.getKey());
            var factors = entry.getValue();
            if (bone == null || !factors.isJsonArray() || factors.getAsJsonArray().size() != 3)
                throw new IllegalArgumentException("unknown baby bone or invalid scale vector");
            var axes = factors.getAsJsonArray();
            scales.add(new BabyBoneScales(bone, factor(axes.get(0)), factor(axes.get(1)), factor(axes.get(2)),
                    0, 0, 0));
        }
        return List.copyOf(scales);
    }

    private static float factor(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("baby bone scale must be a number");
        float f = value.getAsFloat();
        if (!(f > 0 && f <= 16)) throw new IllegalArgumentException("baby bone scale out of range");
        return f;
    }

    private static float pixels(JsonElement value, float scale) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("baby translation must be numeric");
        float t = value.getAsFloat();
        if (!(Math.abs(t) <= 16)) throw new IllegalArgumentException("baby translation out of range");
        return 16 * scale * t;
    }

    void apply() {
        bone.x += dx;
        bone.y += dy;
        bone.z += dz;
        bone.xScale *= x;
        bone.yScale *= y;
        bone.zScale *= z;
    }
}
