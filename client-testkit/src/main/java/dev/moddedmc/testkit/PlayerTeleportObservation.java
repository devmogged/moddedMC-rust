package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.List;

/** First actual resolved local-player teleport in one bounded, explicitly armed window. */
final class PlayerTeleportObservation {
    static final int LIMIT = 120;

    record Sample(long tick, double x, double y, double z, boolean riding, String playerUuid) {
        boolean matches(double ex, double ey, double ez, boolean expectedRiding) {
            return Double.compare(x, ex) == 0 && Double.compare(y, ey) == 0
                    && Double.compare(z, ez) == 0 && riding == expectedRiding;
        }
    }

    record Snapshot(long armedTick, Sample sample, String error) {
        boolean finished() { return sample != null || error != null; }

        JsonObject evidence() {
            return Wire.object("armed_tick", armedTick, "received_tick", sample == null ? null : sample.tick(),
                    "pos", sample == null ? null : List.of(sample.x(), sample.y(), sample.z()),
                    "riding", sample == null ? null : sample.riding(),
                    "player_uuid", sample == null ? null : sample.playerUuid(), "error", error);
        }
    }

    private final long armedTick;
    private Sample sample;
    private String error;

    PlayerTeleportObservation(long armedTick) {
        if (armedTick < 0) throw new IllegalArgumentException("Invalid teleport observation tick");
        this.armedTick = armedTick;
    }

    void receive(Sample next) {
        if (error != null || sample != null) return;
        if (next.tick() < armedTick || next.tick() - armedTick > LIMIT
                || !Double.isFinite(next.x()) || !Double.isFinite(next.y()) || !Double.isFinite(next.z())
                || next.playerUuid() == null || next.playerUuid().isEmpty()) {
            invalidate("Invalid or expired actual teleport receipt");
            return;
        }
        sample = next;
    }

    void expire(long now) {
        if (now < armedTick || now - armedTick > LIMIT) invalidate("Player teleport observation expired");
    }

    void invalidate(String reason) {
        if (error == null) error = reason;
    }

    Snapshot snapshot() {
        return new Snapshot(armedTick, sample, error);
    }
}
