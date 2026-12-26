package dev.moddedmc.companion;

/** Exact released local chasers for the ordinary observed Toolbox screen. */
final class ToolboxGuiPose {
    private float previousLid, lid, previousDrawers, drawers;
    private static final float SPEED = .2f;
    private static final double EPSILON = 1.0e-5;

    void tick(boolean open) {
        previousLid = lid;
        previousDrawers = drawers;
        float target = open ? 1 : 0;
        lid = Math.abs((double)lid - target) < EPSILON ? target
                : (float)(lid + Math.clamp((double)target - lid, -SPEED, SPEED));
        drawers = Math.abs((double)drawers - target) < EPSILON ? target
                : (float)(drawers + ((double)target - drawers) * SPEED);
    }

    private static float sample(float previous, float current, float partial) {
        return (float)(previous + ((double)current - previous) * Math.clamp(partial, 0f, 1f));
    }

    float lid(float partial) { return sample(previousLid, lid, partial); }
    float drawers(float partial) { return sample(previousDrawers, drawers, partial); }
    boolean closed() { return previousLid == 0 && lid == 0 && previousDrawers == 0 && drawers == 0; }
}
