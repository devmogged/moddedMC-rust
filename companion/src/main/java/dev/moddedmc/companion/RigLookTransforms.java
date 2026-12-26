package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.model.geom.ModelPart;

/** Optional local look rotations, with explicit per-bone gains and output limits. */
final class RigLookTransforms {
    record Channel(String part, float yawGain, float pitchGain, float yawLimit, float pitchLimit) {}

    private static final Set<String> FIELDS = Set.of("part", "yaw_gain", "pitch_gain",
            "yaw_limit_degrees", "pitch_limit_degrees");

    static List<Channel> parse(JsonObject model, Set<String> parts, String scatterTemplate) {
        if (!model.has("look_transforms")) return List.of();
        var value = model.get("look_transforms");
        if (!value.isJsonArray()) throw new IllegalArgumentException("mob look transforms must be an array");
        var rows = value.getAsJsonArray();
        if (rows.isEmpty() || rows.size() > Math.min(64, parts.size()))
            throw new IllegalArgumentException("mob look transform count");
        var seen = new HashSet<String>();
        var result = new ArrayList<Channel>(rows.size());
        for (var row : rows) {
            if (!row.isJsonObject()) throw new IllegalArgumentException("mob look transform must be an object");
            var object = row.getAsJsonObject();
            if (!object.keySet().equals(FIELDS)) throw new IllegalArgumentException("mob look transform fields");
            var name = object.get("part");
            if (!name.isJsonPrimitive() || !name.getAsJsonPrimitive().isString())
                throw new IllegalArgumentException("mob look transform part");
            String part = name.getAsString();
            if (!parts.contains(part) || part.equals(scatterTemplate) || !seen.add(part))
                throw new IllegalArgumentException("unknown, scatter-template or duplicate mob look bone");
            result.add(new Channel(part, number(object, "yaw_gain", -4, 4),
                    number(object, "pitch_gain", -4, 4),
                    number(object, "yaw_limit_degrees", 0, 180),
                    number(object, "pitch_limit_degrees", 0, 180)));
        }
        return List.copyOf(result);
    }

    private static float number(JsonObject object, String key, double min, double max) {
        var value = object.get(key);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("mob look transform number");
        double raw = value.getAsDouble();
        if (!Double.isFinite(raw) || raw < min || raw > max)
            throw new IllegalArgumentException("mob look transform bounds");
        return (float) raw;
    }

    private static float rotation(float degrees, float gain, float limit) {
        // Clamp the gained degree value before converting to the model's radian units.
        double clamped = Math.max(-limit, Math.min(limit, (double) degrees * gain));
        return (float) Math.toRadians(clamped);
    }

    private static float addFinite(float current, float delta) {
        if (delta == 0) return current;
        float total = current + delta;
        return Float.isFinite(total) ? total : current;
    }

    static void apply(List<Channel> channels, Map<String, ModelPart> parts,
                      boolean livingLook, float headYaw, float headPitch) {
        if (!livingLook || !Float.isFinite(headYaw) || !Float.isFinite(headPitch)) return;
        for (var channel : channels) {
            var part = parts.get(channel.part());
            part.xRot = addFinite(part.xRot, rotation(headPitch, channel.pitchGain(), channel.pitchLimit()));
            part.yRot = addFinite(part.yRot, rotation(headYaw, channel.yawGain(), channel.yawLimit()));
        }
    }

    private RigLookTransforms() {}
}
