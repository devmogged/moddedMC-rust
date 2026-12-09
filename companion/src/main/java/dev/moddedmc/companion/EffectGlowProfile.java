package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import net.minecraft.world.phys.Vec3;

/** Source-authored color and opacity of a custom status-effect bloom mask. */
record EffectGlowProfile(int highAmplifier, Vec3 base, Vec3 pulse, Vec3 highBase, Vec3 highPulse,
                         float opacityPerLevel, float highOpacity, float frequency) {
    static EffectGlowProfile read(JsonObject json) {
        int threshold = json.get("high_amplifier").getAsBigDecimal().intValueExact();
        if (threshold < 0 || threshold > 255) throw new IllegalArgumentException("glow amplifier");
        var base = vector(json, "base");
        var pulse = vector(json, "pulse");
        var highBase = vector(json, "high_base");
        var highPulse = vector(json, "high_pulse");
        if (!validRange(base, pulse) || !validRange(highBase, highPulse)) {
            throw new IllegalArgumentException("glow color exceeds mask range");
        }
        return new EffectGlowProfile(threshold, base, pulse, highBase, highPulse,
                number(json, "opacity_per_level", 0, 1), number(json, "high_opacity", 0, 1),
                number(json, "frequency", 0, 10000));
    }

    private static boolean validRange(Vec3 base, Vec3 pulse) {
        return base.x + pulse.x * 2 <= 2 && base.y + pulse.y * 2 <= 2 && base.z + pulse.z * 2 <= 2;
    }

    private static float number(JsonObject json, String key, float min, float max) {
        float value = json.get(key).getAsFloat();
        if (!Float.isFinite(value) || value < min || value > max) throw new IllegalArgumentException("invalid glow " + key);
        return value;
    }

    private static Vec3 vector(JsonObject json, String key) {
        var row = json.getAsJsonArray(key);
        if (row.size() != 3) throw new IllegalArgumentException("glow color vector");
        var value = new Vec3(row.get(0).getAsDouble(), row.get(1).getAsDouble(), row.get(2).getAsDouble());
        if (!value.isFinite() || value.x < 0 || value.y < 0 || value.z < 0 ||
                value.x > 2 || value.y > 2 || value.z > 2) throw new IllegalArgumentException("invalid glow color");
        return value;
    }

    Vec3 color(int amplifier, long gameTime, float partial) {
        boolean high = amplifier >= highAmplifier;
        double phase = Math.sin(((Math.floorMod(gameTime, 24000) + partial) / 24000.0) * frequency) + 1;
        return (high ? highBase : base).add((high ? highPulse : pulse).scale(phase));
    }

    float opacity(int amplifier) {
        return amplifier >= highAmplifier ? highOpacity : Math.min(1, (amplifier + 1) * opacityPerLevel);
    }

    int maskColor(int amplifier, long gameTime, float partial) {
        var rgb = color(amplifier, gameTime, partial);
        // The normalized vertex color encodes [0,2] RGB; the mask shader decodes it.
        return Math.round(opacity(amplifier) * 255) << 24 | (int)Math.round(rgb.x * 127.5) << 16
                | (int)Math.round(rgb.y * 127.5) << 8 | (int)Math.round(rgb.z * 127.5);
    }
}
