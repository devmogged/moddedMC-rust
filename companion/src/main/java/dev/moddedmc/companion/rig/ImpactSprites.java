package dev.moddedmc.companion.rig;

/** Resolve a timed impact step against a possibly shorter sprite set. */
final class ImpactSprites {
    private ImpactSprites() {}

    static int index(int step, int steps, int sprites) {
        if (steps < 1 || steps > 64 || sprites < 1 || sprites > 64) return -1;
        if (steps == 1 || step <= 0) return 0;
        // SpriteSet.get(step, steps - 1) uses integer interpolation between endpoints.
        return Math.min(step, steps - 1) * (sprites - 1) / (steps - 1);
    }
}
