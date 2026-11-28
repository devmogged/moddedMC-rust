package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import net.minecraft.client.Minecraft;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

/** A local pick hint; the host independently tests its own current region bounds. */
public final class MultipartTargeting {
    private static final int MAX_ENTITIES = 256;
    private static final Map<Integer, Snapshot> snapshots = new HashMap<>();

    private record Snapshot(UUID uuid, List<AABB> boxes, int tick) {}

    private MultipartTargeting() {}

    static void clear() { snapshots.clear(); }

    static void receive(Minecraft client, byte[] packet) {
        if (client.player == null || client.level == null) return;
        ByteBuffer data = ByteBuffer.wrap(packet);
        data.position(2);
        int id = data.getInt();
        UUID uuid = new UUID(data.getLong(), data.getLong());
        int count = Byte.toUnsignedInt(data.get());
        if (count > 64 || data.remaining() != count * 24) return;
        if (count == 0) {
            snapshots.remove(id);
            return;
        }
        List<AABB> boxes = new ArrayList<>(count);
        for (int i = 0; i < count; i++) {
            float x = data.getFloat(), y = data.getFloat(), z = data.getFloat();
            float X = data.getFloat(), Y = data.getFloat(), Z = data.getFloat();
            if (!(x >= -64 && y >= -64 && z >= -64 && X <= 64 && Y <= 64 && Z <= 64
                    && x < X && y < Y && z < Z)) return;
            boxes.add(new AABB(x, y, z, X, Y, Z));
        }
        int now = client.player.tickCount;
        snapshots.entrySet().removeIf(entry -> now - entry.getValue().tick() > 10
                || now < entry.getValue().tick());
        if (snapshots.size() < MAX_ENTITIES || snapshots.containsKey(id)) {
            snapshots.put(id, new Snapshot(uuid, List.copyOf(boxes), now));
        }
    }

    /** Request a part attack. Right click retains vanilla body picking. */
    public static boolean attack(Minecraft client) {
        var player = client.player;
        if (player == null || client.level == null || client.gameMode == null
                || player.isSpectator() || !player.isAlive() || snapshots.isEmpty()) return false;
        int now = player.tickCount;
        Vec3 eye = player.getEyePosition();
        double reach = player.entityInteractionRange();
        Vec3 end = eye.add(player.getLookAngle().scale(reach));
        Entity vanilla = client.hitResult instanceof EntityHitResult hit ? hit.getEntity() : null;
        double nearest = reach * reach;
        // The carrier is just the broad body for use interactions. Do not let its
        // box hide one of its own detailed attack regions.
        if (client.hitResult != null && client.hitResult.getType() != HitResult.Type.MISS
                && (vanilla == null || !snapshots.containsKey(vanilla.getId()))) {
            nearest = Math.min(nearest, eye.distanceToSqr(client.hitResult.getLocation()));
        }
        Entity target = null;
        for (var entry : snapshots.entrySet()) {
            var sample = entry.getValue();
            if (now < sample.tick() || now - sample.tick() > 10) continue;
            Entity entity = client.level.getEntity(entry.getKey());
            if (entity == null || !entity.isAlive() || !entity.getUUID().equals(sample.uuid())
                    || entity == player.getVehicle()) continue;
            Vec3 origin = entity.position();
            for (AABB relative : sample.boxes()) {
                AABB box = relative.move(origin).inflate(0.15);
                var hit = box.contains(eye) ? java.util.Optional.of(eye) : box.clip(eye, end);
                if (hit.isEmpty()) continue;
                double distance = eye.distanceToSqr(hit.get());
                if (distance < nearest) {
                    nearest = distance;
                    target = entity;
                }
            }
        }
        if (target == null) return false;
        if (!PlayerActions.attackMultipart(client, target)) return false;
        player.swing(InteractionHand.MAIN_HAND, player.getMainHandItem().getAttackAnimation(), false);
        return true;
    }
}
