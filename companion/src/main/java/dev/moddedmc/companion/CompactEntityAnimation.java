package dev.moddedmc.companion;

import java.util.HashMap;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.protocol.game.ClientboundMoveEntityPacket;
import net.minecraft.network.protocol.game.VecDelta;
import net.minecraft.network.protocol.game.VecDeltaCodec;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.PositionPath;

/**
 * Client-side constant-velocity linear position prediction for {@link Protocol#COMPACT_ENTITY_ANIMATION}.
 * Mirrors Pumpkin's {@code entity_tracker.rs}: after two consecutive ticks with the same non-zero
 * {@link VecDelta.Linear} and {@code onGround} flag, repeats that delta locally for up to 120 ticks
 * until the server sends a zero-delta stop, a new delta, rotation, teleport, sync, or removal.
 */
public final class CompactEntityAnimation {
    private static final int MAX_PREDICTED_TICKS = 120;

    static final class Entry {
        VecDelta.Linear delta;
        boolean onGround;
        long lastTick;
        int streak;
        int predictedTicks;
    }

    private static final Map<Integer, Entry> TRACKED = new HashMap<>();
    private static ClientLevel trackedLevel;
    private static long clientTick;

    private CompactEntityAnimation() {}

    static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            if (!Companion.canUseCompactEntityAnimation() || client.level == null) {
                clear();
                return;
            }
            if (trackedLevel != client.level) {
                TRACKED.clear();
                trackedLevel = client.level;
            }
            tickLevel(client.level);
        });
    }

    static void clear() {
        TRACKED.clear();
        trackedLevel = null;
        clientTick = 0;
    }

    public static void onMovePacket(ClientboundMoveEntityPacket packet, Entity entity) {
        if (!Companion.canUseCompactEntityAnimation() || entity == null) {
            return;
        }
        int id = entity.getId();
        if (!packet.hasPosition() || packet.hasRotation()) {
            TRACKED.remove(id);
            return;
        }
        if (!(packet.getPositionDelta() instanceof VecDelta.Linear linear)) {
            TRACKED.remove(id);
            return;
        }
        recordLinearMove(TRACKED, id, linear, packet.isOnGround(), clientTick);
    }

    public static void onResetEntity(int entityId) {
        TRACKED.remove(entityId);
        DisplaySpin.removeEntity(entityId);
    }

    public static void onRespawn() {
        TRACKED.clear();
        DisplaySpin.clear();
    }

    static void recordLinearMove(
            Map<Integer, Entry> map, int entityId, VecDelta.Linear linear, boolean onGround, long tick) {
        if (linear.xa() == 0 && linear.ya() == 0 && linear.za() == 0) {
            map.remove(entityId);
            return;
        }
        Entry entry = map.get(entityId);
        if (entry != null
                && (tick == entry.lastTick || tick == entry.lastTick + 1)
                && entry.streak >= 1
                && entry.onGround == onGround
                && entry.delta.equals(linear)) {
            entry.streak = 2;
            entry.lastTick = tick;
            entry.predictedTicks = 0;
            return;
        }
        if (entry == null) {
            entry = new Entry();
            map.put(entityId, entry);
        }
        entry.delta = linear;
        entry.onGround = onGround;
        entry.lastTick = tick;
        entry.streak = 1;
        entry.predictedTicks = 0;
    }

    static VecDelta.Linear stepPrediction(Map<Integer, Entry> map, int entityId, long tick) {
        Entry entry = map.get(entityId);
        if (entry == null || entry.streak < 2 || entry.lastTick == tick) {
            return null;
        }
        if (entry.predictedTicks >= MAX_PREDICTED_TICKS) {
            if (tick - entry.lastTick > 2) {
                map.remove(entityId);
            }
            return null;
        }
        entry.predictedTicks++;
        entry.lastTick = tick;
        return entry.delta;
    }

    private static void tickLevel(ClientLevel level) {
        long tick = ++clientTick;
        if (TRACKED.isEmpty()) {
            return;
        }
        var iter = TRACKED.entrySet().iterator();
        while (iter.hasNext()) {
            var mapEntry = iter.next();
            int entityId = mapEntry.getKey();
            Entry entry = mapEntry.getValue();
            if (entry.lastTick == tick) {
                continue;
            }
            if (entry.streak < 2) {
                if (tick - entry.lastTick > 2) {
                    iter.remove();
                }
                continue;
            }
            if (entry.predictedTicks >= MAX_PREDICTED_TICKS) {
                // Keep the confirmed run briefly so the server's 120-tick refresh packet renews it.
                if (tick - entry.lastTick > 2) {
                    iter.remove();
                }
                continue;
            }
            Entity entity = level.getEntity(entityId);
            if (entity == null || entity.isRemoved()) {
                iter.remove();
                continue;
            }
            entry.predictedTicks++;
            entry.lastTick = tick;
            VecDeltaCodec codec = entity.getPositionCodec();
            PositionPath path = entry.delta.decode(codec);
            codec.setBase(path.endPosition());
            if (!entity.isLocalInstanceAuthoritative()) {
                entity.moveOrInterpolateTo(path);
                entity.setOnGround(entry.onGround);
            }
        }
    }
}
