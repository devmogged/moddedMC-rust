package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.util.Mth;

/** Optional numeric local cycles on known baked bones; no script or world time access. */
final class RigCycles {
    private static final Set<String> FIELDS = Set.of("part", "axis", "clock", "frequency", "amplitude",
            "phase", "bias", "inverted");

    static List<RigCycle> parse(JsonObject model, Set<String> parts, String scatterTemplate) {
        if (!model.has("cycles")) return List.of();
        var value = model.get("cycles");
        if (!value.isJsonArray()) throw new IllegalArgumentException("mob rig cycles must be an array");
        var rows = value.getAsJsonArray();
        if (rows.size() > 64) throw new IllegalArgumentException("too many mob rig cycles");
        var result = new ArrayList<RigCycle>(rows.size());
        var channels = new HashSet<List<String>>();
        for (var row : rows) {
            if (!row.isJsonObject()) throw new IllegalArgumentException("mob rig cycle must be an object");
            var r = row.getAsJsonObject();
            if (!r.keySet().equals(FIELDS)) throw new IllegalArgumentException("mob rig cycle fields");
            String part = string(r, "part");
            var axis = RigCycle.Axis.valueOf(string(r, "axis").toUpperCase(Locale.ROOT));
            var clock = RigCycle.Clock.valueOf(string(r, "clock").toUpperCase(Locale.ROOT));
            // Generated scatter copies reset to the template's initial pose, not this submitted pose.
            if (part.equals(scatterTemplate) || !parts.contains(part)
                    || !channels.add(List.of(part, axis.name(), clock.name()))) {
                throw new IllegalArgumentException("unknown, scatter-template or duplicate mob rig channel");
            }
            var inverted = r.get("inverted");
            if (!inverted.isJsonPrimitive() || !inverted.getAsJsonPrimitive().isBoolean()) {
                throw new IllegalArgumentException("mob rig cycle inversion");
            }
            result.add(new RigCycle(part, axis, clock, number(r, "frequency"), number(r, "amplitude"),
                    number(r, "phase"), number(r, "bias"), inverted.getAsBoolean()));
        }
        return List.copyOf(result);
    }

    private static String string(JsonObject data, String name) {
        var value = data.get(name);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString())
            throw new IllegalArgumentException("mob rig cycle string");
        return value.getAsString();
    }

    private static float number(JsonObject data, String name) {
        var value = data.get(name);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("mob rig cycle number");
        return value.getAsFloat();
    }

    static void apply(List<RigCycle> cycles, Map<String, ModelPart> parts, float entityAge,
                      float stride, float strideAmount) {
        for (var cycle : cycles) {
            var part = parts.get(cycle.part());
            float delta = cycle.sample(entityAge, stride, strideAmount, Mth::cos);
            switch (cycle.axis()) {
                case PITCH -> part.xRot = addFinite(part.xRot, delta);
                case YAW -> part.yRot = addFinite(part.yRot, delta);
                case ROLL -> part.zRot = addFinite(part.zRot, delta);
                case BOUNCE_Y, SINE_Y -> part.y = addFinite(part.y, delta);
            }
        }
    }

    private static float addFinite(float current, float delta) {
        float result = current + delta;
        return Float.isFinite(result) ? result : current;
    }

    private RigCycles() {}
}
