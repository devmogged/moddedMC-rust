package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import net.minecraft.util.RandomSource;
import net.minecraft.world.phys.Vec3;

/** A bounded, buoyant particle profile with the legacy normalized launch distribution. */
record DriftingPuff(double lifetimeFloor, double velocityJitter, double launchSpeed, double launchRise,
                    double velocityScale, double riseMin, double riseMax, float drag, float sizeJitter,
                    float growRate, Vec3 colorMin, Vec3 colorMax, String blueFrom, int blockLight) {
    static DriftingPuff read(JsonObject row, int lifetime) {
        var puff = new DriftingPuff(number(row, "lifetime_floor", .01, 1),
                number(row, "velocity_jitter", 0, 2), number(row, "launch_speed", 0, 1),
                number(row, "launch_rise", -1, 1), number(row, "velocity_scale", 0, 1),
                number(row, "rise_min", -1, 1), number(row, "rise_max", -1, 1),
                (float) number(row, "drag", 0, 1), (float) number(row, "size_jitter", 0, .5),
                (float) number(row, "grow_rate", 1, 1200), vector(row, "color_min"), vector(row, "color_max"),
                row.get("blue_from").getAsString(), (int) number(row, "block_light", 0, 15));
        if (lifetime / puff.lifetimeFloor > 1200 || puff.riseMax < puff.riseMin
                || puff.colorMin.x > puff.colorMax.x || puff.colorMin.y > puff.colorMax.y
                || puff.colorMin.z > puff.colorMax.z
                || !java.util.Set.of("red", "green", "independent").contains(puff.blueFrom)) {
            throw new IllegalArgumentException("invalid drifting puff profile");
        }
        return puff;
    }

    private static double number(JsonObject row, String key, double min, double max) {
        double value = row.get(key).getAsDouble();
        if (!Double.isFinite(value) || value < min || value > max) throw new IllegalArgumentException("invalid puff " + key);
        return value;
    }

    private static Vec3 vector(JsonObject row, String key) {
        var values = row.getAsJsonArray(key);
        if (values.size() != 3) throw new IllegalArgumentException("invalid puff color");
        var result = new Vec3(values.get(0).getAsDouble(), values.get(1).getAsDouble(), values.get(2).getAsDouble());
        if (!result.isFinite() || result.x < 0 || result.x > 1 || result.y < 0 || result.y > 1
                || result.z < 0 || result.z > 1) throw new IllegalArgumentException("invalid puff color");
        return result;
    }

    int lifetime(int base, float sample) {
        return Math.max(1, (int) (base / (lifetimeFloor + (1.0 - lifetimeFloor) * sample)));
    }

    double rise(float sample) { return riseMin + (riseMax - riseMin) * sample; }

    float size(float min, float max, RandomSource random) {
        return (min + (max - min) * random.nextFloat()) * (1 - sizeJitter + 2 * sizeJitter * random.nextFloat());
    }

    float scale(float time, int lifetime) { return Math.clamp(time / lifetime * growRate, 0, 1); }

    Vec3 velocity(Vec3 input, RandomSource random) {
        var jittered = input.add((random.nextDouble() * 2 - 1) * velocityJitter,
                (random.nextDouble() * 2 - 1) * velocityJitter, (random.nextDouble() * 2 - 1) * velocityJitter);
        double magnitude = launchSpeed * (1 + random.nextDouble() + random.nextDouble());
        return jittered.normalize().scale(magnitude).add(0, launchRise, 0).scale(velocityScale);
    }

    Vec3 color(RandomSource random) {
        float red = (float) (colorMin.x + (colorMax.x - colorMin.x) * random.nextFloat());
        float green = (float) (colorMin.y + (colorMax.y - colorMin.y) * random.nextFloat());
        float blue = switch (blueFrom) {
            case "red" -> red;
            case "green" -> green;
            default -> (float) (colorMin.z + (colorMax.z - colorMin.z) * random.nextFloat());
        };
        return new Vec3(red, green, blue);
    }
}
