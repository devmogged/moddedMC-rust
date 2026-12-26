package dev.moddedmc.testkit;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.List;

/** Bounded test-only observations of actual client ticks, not projected physics or input. */
final class LandingObservation {
    private static final int WINDOW = 28;
    static final int LIMIT = 180;
    private static final double EPS = 0.035;

    record Sample(long tick, double x, double y, double z, double velocityY,
                  boolean grounded, boolean sneakHeld, boolean sneaking, boolean crouching) {}
    record Snapshot(boolean finished, String error, boolean expectedSneaking, Long startTick,
                    Long contactTick, Double startY, Double contactY, Double peakRise,
                    Double peakUpwardVelocity, int ticksAfterContact, List<Sample> samples) {
        JsonObject evidence() {
            var trace = new JsonArray();
            for (var sample : samples) {
                trace.add(Wire.object("tick", sample.tick(), "x", sample.x(), "feet_y", sample.y(),
                        "z", sample.z(), "velocity_y", sample.velocityY(), "grounded", sample.grounded(),
                        "sneak_held", sample.sneakHeld(), "sneaking", sample.sneaking(),
                        "crouching", sample.crouching()));
            }
            return Wire.object("finished", finished, "error", error, "crouching", expectedSneaking,
                    "start_tick", startTick, "contact_tick", contactTick, "start_y", startY,
                    "contact_y", contactY, "peak_rise", peakRise, "peak_upward_velocity", peakUpwardVelocity,
                    "ticks_after_contact", ticksAfterContact, "samples", trace);
        }
    }

    private final double x, floor, z;
    private final boolean expectedSneaking;
    private final List<Sample> samples = new ArrayList<>();
    private int observed;
    private boolean descended;
    private Sample start, contact;
    private double previousY, peak, upwardVelocity;
    private String failure;

    LandingObservation(double x, double floor, double z, boolean expectedSneaking) {
        if (!Double.isFinite(x) || !Double.isFinite(floor) || !Double.isFinite(z))
            throw new IllegalArgumentException("Landing position must be finite");
        this.x = x;
        this.floor = floor;
        this.z = z;
        this.expectedSneaking = expectedSneaking;
    }

    void sample(Sample sample) {
        if (done()) return;
        if (samples.size() == LIMIT) {
            abort("Timed out before a complete landing");
            return;
        }
        if (sample.tick() < 0 || (!samples.isEmpty()
                && sample.tick() != samples.getLast().tick() + 1)) {
            abort("Missing or repeated client tick");
            return;
        }
        if (!Double.isFinite(sample.x()) || !Double.isFinite(sample.y()) || !Double.isFinite(sample.z())
                || !Double.isFinite(sample.velocityY())) {
            abort("Invalid client motion sample");
            return;
        }
        // Keep every actual tick from arming, including the preceding pad. Invalid values
        // are refused before serialization; the bounded valid prefix remains available.
        Sample prior = samples.isEmpty() ? null : samples.getLast();
        samples.add(sample);
        double y = sample.y();
        boolean inside = insidePad(sample);
        if (start == null) {
            // A separately positioned preceding pad can be the explicit setup teleport.
            // A discontinuous rise/drop while already inside this pad cannot qualify.
            if (inside && prior != null && insidePad(prior) && Math.abs(y - prior.y()) > 2) {
                abort("Discontinuous movement before drop");
                return;
            }
            // A preceding pad or first observation on the ground is not a drop.
            if (!inside || y < floor + 2.0 || sample.grounded()) return;
            start = sample;
            previousY = y;
        }
        if (!inside || sample.sneakHeld() != expectedSneaking || sample.sneaking() != expectedSneaking) {
            abort("Player left the pad or changed sneak state");
            return;
        }
        if (Math.abs(y - previousY) > 2) {
            abort("Discontinuous movement");
            return;
        }
        if (y < previousY - 0.02) descended = true;
        if (y < floor - EPS) {
            abort("Fell through the expected surface");
            return;
        }
        previousY = y;
        if (contact == null) {
            // A rebound need not leave the grounded flag set on the same tick.
            // Retain the actual flag rather than inferring it from this surface witness.
            if (!descended || Math.abs(y - floor) > EPS) return;
            contact = sample;
            peak = y;
            upwardVelocity = sample.velocityY();
            return;
        }
        peak = Math.max(peak, y);
        upwardVelocity = Math.max(upwardVelocity, sample.velocityY());
        observed++;
    }

    private boolean insidePad(Sample sample) {
        return Math.abs(sample.x() - x) <= 0.35 && Math.abs(sample.z() - z) <= 0.35;
    }

    void abort(String reason) {
        if (!done()) failure = reason;
    }

    boolean done() {
        return failure != null || observed >= WINDOW;
    }

    Snapshot snapshot() {
        return new Snapshot(done(), failure, expectedSneaking, start == null ? null : start.tick(),
                contact == null ? null : contact.tick(), start == null ? null : start.y(),
                contact == null ? null : contact.y(), contact == null ? null : peak - contact.y(),
                contact == null ? null : upwardVelocity, observed, List.copyOf(samples));
    }
}
