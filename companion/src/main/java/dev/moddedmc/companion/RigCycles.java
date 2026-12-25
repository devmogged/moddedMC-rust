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

/** A data pack supplies only numbers, enum names, and bones that exist in the baked rig. */
final class RigCycles {
    private static final Set<String> FIELDS = Set.of("part", "axis", "clock", "frequency", "amplitude",
            "phase", "bias", "inverted");

    static List<RigCycle> parse(JsonObject model, Set<String> parts) {
        if (!model.has("cycles")) return List.of();
        var rows = model.getAsJsonArray("cycles");
        if (rows.size() > 64) throw new IllegalArgumentException("too many mob rig cycles");
        var result = new ArrayList<RigCycle>(rows.size());
        var channels = new HashSet<List<String>>();
        for (var row : rows) {
            var r = row.getAsJsonObject();
            if (!r.keySet().equals(FIELDS)) throw new IllegalArgumentException("mob rig cycle fields");
            String part = r.get("part").getAsString();
            var axis = RigCycle.Axis.valueOf(r.get("axis").getAsString().toUpperCase(Locale.ROOT));
            var clock = RigCycle.Clock.valueOf(r.get("clock").getAsString().toUpperCase(Locale.ROOT));
            if (!parts.contains(part) || !channels.add(List.of(part, axis.name(), clock.name()))) {
                throw new IllegalArgumentException("unknown or duplicate mob rig channel");
            }
            if (!r.get("inverted").getAsJsonPrimitive().isBoolean()) {
                throw new IllegalArgumentException("mob rig cycle inversion");
            }
            result.add(new RigCycle(part, axis, clock, number(r, "frequency"), number(r, "amplitude"),
                    number(r, "phase"), number(r, "bias"), r.get("inverted").getAsBoolean()));
        }
        return List.copyOf(result);
    }

    private static float number(JsonObject data, String name) {
        var value = data.getAsJsonPrimitive(name);
        if (!value.isNumber()) throw new IllegalArgumentException("mob rig cycle number");
        return value.getAsFloat();
    }

    static void apply(List<RigCycle> cycles, Map<String, ModelPart> parts, float entityAge,
                      float stride, float strideAmount) {
        for (var cycle : cycles) {
            var part = parts.get(cycle.part());
            float delta = cycle.sample(entityAge, stride, strideAmount, Mth::cos);
            switch (cycle.axis()) {
                case PITCH -> part.xRot += delta;
                case YAW -> part.yRot += delta;
                case ROLL -> part.zRot += delta;
                case BOUNCE_Y -> part.y += delta;
            }
        }
    }

    private RigCycles() {}
}
