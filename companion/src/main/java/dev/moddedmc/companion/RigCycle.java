package dev.moddedmc.companion;

/** Bounded additive local visual motion on a baked bone, using only sampled animation clocks. */
record RigCycle(String part, Axis axis, Clock clock, float frequency, float amplitude,
                float phase, float bias, boolean inverted) {
    enum Axis { PITCH, YAW, ROLL, BOUNCE_Y, SINE_Y }
    enum Clock { ENTITY, STRIDE }
    interface Cosine { float at(float phase); }

    RigCycle {
        if (part == null || part.isEmpty() || part.length() > 128 || axis == null || clock == null
                || !bounded(frequency, 0, 32) || !bounded(amplitude, 0, 16)
                || !bounded(phase, -32, 32) || !bounded(bias, -16, 16)
                || axis == Axis.BOUNCE_Y && (inverted || bias != 0 || phase != 0)) {
            throw new IllegalArgumentException("invalid mob rig cycle");
        }
    }

    private static boolean bounded(float value, float low, float high) {
        return Float.isFinite(value) && value >= low && value <= high;
    }

    float sample(float entityAge, float stride, float strideAmount, Cosine cosine) {
        float time = clock == Clock.ENTITY ? entityAge : stride;
        float amount = clock == Clock.ENTITY ? 1 : strideAmount;
        if (!Float.isFinite(time) || !Float.isFinite(amount) || amount <= 0) return 0;
        float angle = time * frequency;
        if (!Float.isFinite(angle)) return 0;
        float delta;
        if (axis == Axis.BOUNCE_Y) {
            delta = (float) -Math.abs(Math.sin(angle) * amount * amplitude);
        } else if (axis == Axis.SINE_Y) {
            float offset = (float) Math.sin(angle + phase) * amplitude * amount + bias * amount;
            delta = inverted ? -offset : offset;
        } else {
            float rotation = cosine.at(angle + phase) * amplitude * amount + bias * amount;
            delta = inverted ? -rotation : rotation;
        }
        return Float.isFinite(delta) ? delta : 0;
    }
}
