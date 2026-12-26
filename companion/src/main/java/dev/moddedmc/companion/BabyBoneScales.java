package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.minecraft.client.model.geom.ModelPart;

/** Optional baby_bone_scales local axes, resolved to this rig's own baked joints. */
record BabyBoneScales(ModelPart bone, float x, float y, float z) {
    static List<BabyBoneScales> parse(JsonObject model, Map<String, ModelPart> bones, String scatterTemplate) {
        if (!model.has("baby_bone_scales")) return List.of();
        var value = model.get("baby_bone_scales");
        if (!value.isJsonObject()) throw new IllegalArgumentException("baby bone scales must be an object");
        var entries = value.getAsJsonObject();
        if (entries.size() > bones.size()) throw new IllegalArgumentException("too many baby bones");
        var scales = new ArrayList<BabyBoneScales>(entries.size());
        for (var entry : entries.entrySet()) {
            // Generated scatter instances restore their own initial pose; do not silently drop this factor.
            if (entry.getKey().equals(scatterTemplate))
                throw new IllegalArgumentException("baby bone scales cannot target the scatter template");
            var bone = bones.get(entry.getKey());
            var factors = entry.getValue();
            if (bone == null || !factors.isJsonArray() || factors.getAsJsonArray().size() != 3)
                throw new IllegalArgumentException("unknown baby bone or invalid scale vector");
            var axes = factors.getAsJsonArray();
            scales.add(new BabyBoneScales(bone, factor(axes.get(0)), factor(axes.get(1)), factor(axes.get(2))));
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

    void apply() {
        bone.xScale *= x;
        bone.yScale *= y;
        bone.zScale *= z;
    }
}
