package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.ArrayList;
import java.util.List;

/** Bounded scene-local part animation driven by the storyboard's block entity data. */
final class PonderPartAnimation {
    private static final int MAX_PARTS = 16;

    record Pose(String name, Identifier model, Vector3f offset, Quaternionf rotation,
                float scale, @Nullable Integer tint, float progress, float extension, boolean active) {}

    private record Part(String name, Identifier model, @Nullable Identifier activeModel,
                        Vector3f offset, Vector3f travel, Vector3f degrees, Vector3f pivot,
                        Quaternionf orientation, boolean kinetic, float phase,
                        @Nullable Integer startColor, @Nullable Integer endColor) {}

    private record Sample(float progress, float extension, float scale, boolean active) {}

    private sealed interface Motion permits Pulse, Chase, Timer, Bearing, Flap {
        void update(JsonObject data);
        default void tick() {}
        Sample sample(float time, float partial, float phase, float turns);
    }

    /** The storyboard already integrates bearing turns; the parts consume that angle separately from the housing. */
    private static final class Bearing implements Motion {
        @Override public void update(JsonObject data) {}
        @Override public Sample sample(float time, float partial, float phase, float turns) {
            return new Sample(turns, 0, 1, false);
        }
    }

    private static final class Pulse implements Motion {
        final String enabledKey, speedKey;
        final float amplitude, rate, minimumSpeed, divisor;
        boolean enabled;
        float speed;

        Pulse(JsonObject json) {
            enabledKey = key(json, "enabled");
            speedKey = key(json, "speed");
            amplitude = number(json, "amplitude", 0, 0, 0.99f);
            rate = number(json, "rate", 0, 0, 10);
            minimumSpeed = number(json, "minimum_speed", 0, 0, 4096);
            divisor = number(json, "speed_divisor", 1, 0.001f, 4096);
        }

        @Override public void update(JsonObject data) {
            if (data.has(enabledKey)) {
                var value = data.getAsJsonPrimitive(enabledKey);
                enabled = value.isBoolean() ? value.getAsBoolean() : value.getAsFloat() != 0;
            }
            if (data.has(speedKey)) speed = number(data, speedKey, 0, -4096, 4096);
        }

        @Override public Sample sample(float time, float partial, float phase, float turns) {
            float scale = enabled ? 1 + amplitude * Mth.sin((time + phase) * rate
                    * Math.max(minimumSpeed, Math.abs(speed)) / divisor) : 1;
            return new Sample(0, 0, scale, enabled);
        }
    }

    private static final class Chase implements Motion {
        final String valueKey;
        final float factor, maximum;
        float target, value, previous;

        Chase(JsonObject json) {
            valueKey = key(json, "value");
            factor = number(json, "factor", 0.2f, 0, 1);
            maximum = number(json, "maximum", 1, 0.001f, 4096);
        }

        @Override public void update(JsonObject data) {
            if (data.has(valueKey)) target = number(data, valueKey, 0, 0, maximum);
        }

        @Override public void tick() {
            previous = value;
            value = Mth.equal((double)value, target) ? target
                    : (float)(value + ((double)target - value) * factor);
        }

        @Override public Sample sample(float time, float partial, float phase, float turns) {
            float progress = Mth.lerp(partial, previous, value) / maximum;
            return new Sample(progress, 0, 1, false);
        }
    }

    /** A virtual interface holds its timer at the connected threshold, as in Ponder's virtual BE. */
    private static final class Timer implements Motion {
        final String timerKey, distanceKey;
        final int ramp, timeout;
        int timer;
        float distance, value, previous;

        Timer(JsonObject json) {
            timerKey = key(json, "timer");
            distanceKey = key(json, "distance");
            ramp = (int)number(json, "ramp", 4, 1, 100);
            timeout = (int)number(json, "timeout", 60, 1, 12000);
        }

        @Override public void update(JsonObject data) {
            if (data.has(timerKey)) timer = (int)number(data, timerKey, 0, 0, timeout + 2 * ramp);
            if (data.has(distanceKey)) distance = number(data, distanceKey, 0, 0, 16);
        }

        boolean connected() { return timer >= ramp && timer <= timeout + ramp; }

        @Override public void tick() {
            if (timer > 0 && timer != ramp) timer--;
            previous = value;
            value = connected() ? 1 : timer > timeout + ramp
                    ? 1 - (timer - timeout - ramp) / (float)ramp : timer / (float)ramp;
        }

        @Override public Sample sample(float time, float partial, float phase, float turns) {
            float progress = Mth.lerp(partial, previous, value);
            return new Sample(progress, progress * progress * distance / 2, 1, connected());
        }
    }

    private static final class Flap implements Motion {
        final String impulseKey;
        final float decay;
        float value, previous;

        Flap(JsonObject json) {
            impulseKey = key(json, "impulse");
            decay = number(json, "decay", 0.05f, 0, 1);
        }

        @Override public void update(JsonObject data) {
            if (!data.has(impulseKey)) return;
            previous = value;
            value = number(data, impulseKey, 0, -1, 1);
        }

        @Override public void tick() {
            previous = value;
            value = Mth.equal((double) value, 0) ? 0 : (float) (value - (double) value * decay);
        }

        @Override public Sample sample(float time, float partial, float phase, float turns) {
            float flap = Mth.lerp(partial, previous, value);
            float angle = Mth.sin((float) ((1 - Math.abs(flap)) * Math.PI * phase)) * flap;
            return new Sample(flap < 0 ? angle * 0.5f : angle, 0, 1, flap != 0);
        }
    }

    private final Motion motion;
    private final List<Part> parts;
    private final boolean staticOverlay, tickBeforeInstructions;
    private Quaternionf orientation;

    private PonderPartAnimation(Motion motion, List<Part> parts, Quaternionf orientation,
                                boolean staticOverlay, boolean tickBeforeInstructions) {
        this.motion = motion;
        this.parts = parts;
        this.orientation = orientation;
        this.staticOverlay = staticOverlay;
        this.tickBeforeInstructions = tickBeforeInstructions;
    }

    static PonderPartAnimation parse(JsonObject json) {
        var spec = json.getAsJsonObject("motion");
        Motion motion = switch (key(spec, "kind")) {
            case "pulse" -> new Pulse(spec);
            case "chase" -> new Chase(spec);
            case "timer" -> new Timer(spec);
            case "bearing" -> new Bearing();
            case "flap" -> new Flap(spec);
            default -> throw new IllegalArgumentException("Unknown part motion");
        };
        var rows = json.getAsJsonArray("parts");
        if (rows.isEmpty() || rows.size() > MAX_PARTS) throw new IllegalArgumentException("Invalid part count");
        List<Part> parts = new ArrayList<>();
        for (var row : rows) {
            var p = row.getAsJsonObject();
            String name = key(p, "name");
            if (parts.stream().anyMatch(part -> part.name().equals(name))) throw new IllegalArgumentException("Duplicate part");
            parts.add(new Part(name, Identifier.parse(key(p, "model")),
                    p.has("active_model") ? Identifier.parse(key(p, "active_model")) : null,
                    vector(p, "offset", 16), vector(p, "travel", 16), vector(p, "degrees", 3600),
                    vector(p, "pivot", 16), rotation(p), p.has("kinetic") && p.get("kinetic").getAsBoolean(),
                    number(p, "phase", 0, -12000, 12000),
                    p.has("start_color") ? (int)number(p, "start_color", 0, 0, 0xFFFFFF) : null,
                    p.has("end_color") ? (int)number(p, "end_color", 0, 0, 0xFFFFFF) : null));
        }
        var result = new PonderPartAnimation(motion, List.copyOf(parts), rotation(json),
                json.has("static_overlay") && json.get("static_overlay").getAsBoolean(),
                json.has("tick_before_instructions") && json.get("tick_before_instructions").getAsBoolean());
        if (json.has("initial")) result.update(json.getAsJsonObject("initial"));
        return result;
    }

    void update(JsonObject data) { motion.update(data); }
    void tick() { motion.tick(); }
    void orient(JsonObject json) { orientation = rotation(json); }
    boolean staticOverlay() { return staticOverlay; }
    boolean ticksBeforeInstructions() { return tickBeforeInstructions; }

    List<Pose> poses(float time, float partial) {
        return poses(time, partial, 0, 0);
    }

    List<Pose> poses(float time, float partial, float bearingAngle, float kineticAngle) {
        List<Pose> result = new ArrayList<>(parts.size());
        for (Part part : parts) {
            Sample s = motion.sample(time, partial, part.phase(),
                    (part.kinetic() ? kineticAngle : bearingAngle) / Mth.TWO_PI);
            var d = new Vector3f(part.degrees()).mul(s.progress() * Mth.DEG_TO_RAD);
            var local = new Quaternionf().rotateXYZ(d.x, d.y, d.z);
            var offset = new Vector3f(part.offset()).fma(s.extension(), part.travel())
                    .add(part.pivot()).sub(new Vector3f(part.pivot()).rotate(local)).rotate(orientation);
            Integer tint = part.startColor() == null || part.endColor() == null ? null
                    : mix(part.startColor(), part.endColor(), s.progress());
            result.add(new Pose(part.name(), s.active() && part.activeModel() != null ? part.activeModel() : part.model(),
                    offset, new Quaternionf(orientation).mul(local).mul(part.orientation()),
                    s.scale(), tint, s.progress(), s.extension(), s.active()));
        }
        return List.copyOf(result);
    }

    private static int mix(int a, int b, float t) {
        int rgb = 0;
        for (int shift : new int[]{0, 8, 16}) rgb |= (int)Mth.lerp(t, (a >> shift) & 255, (b >> shift) & 255) << shift;
        return rgb;
    }

    private static Quaternionf rotation(JsonObject json) {
        if (!json.has("orientation")) return new Quaternionf();
        var q = PonderScene.floats(json.getAsJsonArray("orientation"));
        if (q.length != 4) throw new IllegalArgumentException("Invalid orientation");
        var rotation = new Quaternionf(q[0], q[1], q[2], q[3]);
        if (!rotation.isFinite() || rotation.lengthSquared() < 1e-6f) throw new IllegalArgumentException("Invalid orientation");
        return rotation.normalize();
    }

    private static Vector3f vector(JsonObject json, String key, float bound) {
        if (!json.has(key)) return new Vector3f();
        var values = PonderScene.floats(json.getAsJsonArray(key));
        if (values.length != 3) throw new IllegalArgumentException("Invalid " + key);
        for (float value : values) if (!Float.isFinite(value) || Math.abs(value) > bound) throw new IllegalArgumentException("Invalid " + key);
        return new Vector3f(values);
    }

    private static float number(JsonObject json, String key, float fallback, float min, float max) {
        float value = json.has(key) ? json.get(key).getAsFloat() : fallback;
        if (!Float.isFinite(value) || value < min || value > max) throw new IllegalArgumentException("Invalid " + key);
        return value;
    }

    private static String key(JsonObject json, String key) {
        String value = json.get(key).getAsString();
        if (value.isBlank() || value.length() > 256) throw new IllegalArgumentException("Invalid " + key);
        return value;
    }
}
