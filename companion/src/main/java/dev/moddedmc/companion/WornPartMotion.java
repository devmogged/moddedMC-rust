package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.util.Mth;

/** Bounded local animation of child parts in a pack-authored worn model. */
record WornPartMotion(ModelPart part, float headYawFactor, ScaleWave scale) {
    static List<WornPartMotion> read(JsonObject mesh, ModelPart root) {
        if (!mesh.has("armor_motion")) return List.of();
        var definitions = mesh.getAsJsonArray("armor_motion");
        if (definitions.size() > 32) throw new IllegalArgumentException("too many worn part motions");
        var motions = new ArrayList<WornPartMotion>();
        var seen = new HashSet<ModelPart>();
        for (var value : definitions) {
            var definition = value.getAsJsonObject();
            String path = definition.get("part").getAsString();
            String[] names = path.split("/", -1);
            if (path.length() > 256 || names.length < 2 || names.length > 12) {
                throw new IllegalArgumentException("expected a worn child part path");
            }
            var part = root;
            for (String name : names) {
                if (name.isEmpty() || !part.hasChild(name)) throw new IllegalArgumentException("unknown worn part " + path);
                part = part.getChild(name);
            }
            if (!seen.add(part)) throw new IllegalArgumentException("duplicate worn part motion " + path);
            float yaw = definition.has("head_yaw_factor")
                    ? bounded(definition.get("head_yaw_factor").getAsFloat(), -2, 2) : 0;
            var scale = definition.has("scale_wave") ? ScaleWave.read(definition.getAsJsonObject("scale_wave")) : null;
            if (yaw == 0 && scale == null) throw new IllegalArgumentException("empty worn part motion");
            motions.add(new WornPartMotion(part, yaw, scale));
        }
        return List.copyOf(motions);
    }

    void apply(float headYaw, float bodyYaw, float age, boolean armorStand) {
        part.loadPose(part.getInitialPose());
        if (headYawFactor != 0) {
            float relative = (float) Math.toRadians(Mth.wrapDegrees(Math.toDegrees(headYaw - bodyYaw)));
            part.yRot += relative * headYawFactor;
        }
        if (scale != null && !(armorStand && scale.staticOnArmorStand())) {
            part.xScale *= scale.sample(0, age);
            part.yScale *= scale.sample(1, age);
            part.zScale *= scale.sample(2, age);
        }
    }

    private static float bounded(float value, float min, float max) {
        if (!Float.isFinite(value) || value < min || value > max) throw new IllegalArgumentException("invalid worn part motion value");
        return value;
    }

    record ScaleWave(float frequency, float[] base, float[] amplitude, float[] phase, boolean staticOnArmorStand) {
        static ScaleWave read(JsonObject json) {
            float frequency = bounded(json.get("frequency").getAsFloat(), 0.0001f, 4);
            var base = vector(json, "base", 0.01f, 4);
            var amplitude = vector(json, "amplitude", 0, 4);
            var phase = vector(json, "phase", -7, 7);
            for (int axis = 0; axis < 3; axis++) {
                if (base[axis] - amplitude[axis] < 0.01f || base[axis] + amplitude[axis] > 4) {
                    throw new IllegalArgumentException("worn part scale is out of range");
                }
            }
            return new ScaleWave(frequency, base, amplitude, phase,
                    json.has("static_on_armor_stand") && json.get("static_on_armor_stand").getAsBoolean());
        }

        private static float[] vector(JsonObject json, String key, float min, float max) {
            var array = json.getAsJsonArray(key);
            if (array.size() != 3) throw new IllegalArgumentException("expected three worn part axes");
            var values = new float[3];
            for (int i = 0; i < 3; i++) values[i] = bounded(array.get(i).getAsFloat(), min, max);
            return values;
        }

        float sample(int axis, float age) {
            return base[axis] + amplitude[axis] * (float) Math.sin(age * frequency + phase[axis]);
        }
    }
}
