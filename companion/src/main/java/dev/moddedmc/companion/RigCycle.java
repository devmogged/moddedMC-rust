package dev.moddedmc.companion;

/** Bounded additive motion on a single source-model bone. No script execution or world clock. */
record RigCycle(String part, Axis axis, Clock clock, float frequency, float amplitude,
                float phase, float bias, boolean inverted) {
    enum Axis { PITCH, YAW, ROLL, BOUNCE_Y }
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
        if (!Float.isFinite(time) || !Float.isFinite(amount) || amount < 0) return 0;
        float angle = time * frequency;
        if (axis == Axis.BOUNCE_Y) return (float) -Math.abs(Math.sin(angle) * amount * amplitude);
        float rotation = cosine.at(angle + phase) * amplitude * amount + bias * amount;
        return inverted ? -rotation : rotation;
    }
}
