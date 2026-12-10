package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import net.minecraft.util.RandomSource;
import net.minecraft.world.phys.Vec3;

/** Bounded motion for particles attached to one exact client entity. */
record EntityAttraction(int lifetimeVariation, float jitter, float launchSpeed, float launchRise,
                        float minSize, float maxSize, float growRate, Vec3 colorMin, Vec3 colorMax,
                        float alphaMin, float alphaMax, float strength,
                        boolean replaceX, boolean replaceY, boolean replaceZ, float drag, boolean collision) {
    static EntityAttraction parse(JsonObject json, int lifetime, float startSize, float endSize) {
        float variation = number(json, "lifetime_variation", 1, 1201 - lifetime);
        if (variation != (int) variation || endSize < startSize)
            throw new IllegalArgumentException("attraction lifetime/size");
        float min = number(json, "size_multiplier_min", 0.01f, 16);
        float max = number(json, "size_multiplier_max", min, 16);
        if (endSize * max > 64) throw new IllegalArgumentException("attraction size");
        var low = color(json, "color_min");
        var high = color(json, "color_max");
        if (low.x > high.x || low.y > high.y || low.z > high.z)
            throw new IllegalArgumentException("attraction color range");
        float alpha = number(json, "alpha_min", 0, 1);
        var axes = json.getAsJsonArray("replace_velocity");
        if (axes.size() != 3 || !json.get("target").getAsString().equals("eye"))
            throw new IllegalArgumentException("attraction target/axes");
        for (var axis : axes)
            if (!axis.isJsonPrimitive() || !axis.getAsJsonPrimitive().isBoolean())
                throw new IllegalArgumentException("attraction axis");
        var collision = json.get("collision");
        if (!collision.isJsonPrimitive() || !collision.getAsJsonPrimitive().isBoolean())
            throw new IllegalArgumentException("attraction collision");
        return new EntityAttraction((int) variation, number(json, "velocity_jitter", 0, 4),
                number(json, "launch_speed", 0, 4), number(json, "launch_rise", -4, 4),
                min, max, number(json, "grow_rate", 1, 1200), low, high, alpha,
                number(json, "alpha_max", alpha, 1), number(json, "attraction", 0, 1),
                axes.get(0).getAsBoolean(), axes.get(1).getAsBoolean(), axes.get(2).getAsBoolean(),
                number(json, "drag", 0, 1), collision.getAsBoolean());
    }

    private static float number(JsonObject json, String key, float min, float max) {
        var value = json.get(key);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("attraction " + key);
        float number = value.getAsFloat();
        if (!Float.isFinite(number) || number < min || number > max)
            throw new IllegalArgumentException("attraction " + key);
        return number;
    }

    private static Vec3 color(JsonObject json, String key) {
        var array = json.getAsJsonArray(key);
        if (array.size() != 3) throw new IllegalArgumentException("attraction color");
        var color = new Vec3(array.get(0).getAsDouble(), array.get(1).getAsDouble(), array.get(2).getAsDouble());
        if (!color.isFinite() || color.x < 0 || color.x > 1 || color.y < 0 || color.y > 1
                || color.z < 0 || color.z > 1) throw new IllegalArgumentException("attraction color");
        return color;
    }

    Vec3 launch(RandomSource random) {
        var direction = new Vec3((random.nextDouble() * 2 - 1) * jitter,
                (random.nextDouble() * 2 - 1) * jitter, (random.nextDouble() * 2 - 1) * jitter);
        return direction.normalize().scale(launchSpeed * (1 + random.nextDouble() + random.nextDouble()))
                .add(0, launchRise, 0);
    }

    Vec3 steer(Vec3 velocity, Vec3 at, Vec3 eye, Vec3 targetVelocity) {
        var pull = eye.add(targetVelocity).subtract(at).normalize().scale(strength);
        return new Vec3(replaceX ? pull.x : velocity.x + pull.x,
                replaceY ? pull.y : velocity.y + pull.y, replaceZ ? pull.z : velocity.z + pull.z);
    }

    float growth(float age, int lifetime) { return Math.clamp(growRate * age / lifetime, 0, 1); }
    static float sample(float min, float max, RandomSource random) {
        return min + (max - min) * random.nextFloat();
    }
}
