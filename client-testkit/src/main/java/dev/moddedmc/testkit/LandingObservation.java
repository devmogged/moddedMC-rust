package dev.moddedmc.testkit;

/** Bounded test-only record of a real player's feet. Never sends input or predicts motion. */
final class LandingObservation {
    private static final int WINDOW = 28;
    private static final int LIMIT = 180;
    private static final double EPS = 0.035;
    final double x, floor, z;
    final boolean crouching;
    private int elapsed, observed;
    private boolean started, descended, contacted;
    private double start, previous, contact, peak;
    private String failure;
    LandingObservation(double x, double floor, double z, boolean crouching) {
        if (!Double.isFinite(x) || !Double.isFinite(floor) || !Double.isFinite(z))
            throw new IllegalArgumentException("Landing position must be finite");
        this.x = x;
        this.floor = floor;
        this.z = z;
        this.crouching = crouching;
    }
    void sample(double px, double y, double pz, boolean sneaking) {
        if (done()) return;
        if (++elapsed > LIMIT) { failure = "Timed out before a complete landing"; return; }
        if (!Double.isFinite(px) || !Double.isFinite(y) || !Double.isFinite(pz)) {
            failure = "Invalid position"; return;
        }
        boolean inside = Math.abs(px - x) <= 0.35 && Math.abs(pz - z) <= 0.35;
        if (!started) {
            // Ignore the preceding pad. A sample first seen on the ground cannot pass.
            if (!inside || y < floor + 2.0) return;
            started = true;
            start = previous = y;
        }
        if (!inside || sneaking != crouching) { failure = "Player left the pad or changed sneak state"; return; }
        if (Math.abs(y - previous) > 2) { failure = "Discontinuous movement"; return; }
        if (y < previous - 0.02) descended = true;
        if (y < floor - EPS) { failure = "Fell through the expected surface"; return; }
        previous = y;
        if (!contacted) {
            if (!descended || Math.abs(y - floor) > EPS) return;
            contacted = true;
            contact = peak = y;
            return;
        }
        peak = Math.max(peak, y);
        observed++;
    }
    boolean done() { return failure != null || observed >= WINDOW; }
    String error() { return failure; }
    int observedTicks() { return observed; }
    double startY() { return start; }
    double contactY() { return contact; }
    double peakRise() { return peak - contact; }
}
