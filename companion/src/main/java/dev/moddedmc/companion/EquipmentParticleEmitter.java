package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.phys.Vec3;

/** Locally emit bounded eye-relative particles from a player's equipped head model. */
record EquipmentParticleEmitter(Identifier particle, List<Vec3> offsets, float frequency,
                                float minimumCosine, float chance, float velocitySpread) {
    static Map<Identifier, List<EquipmentParticleEmitter>> read(JsonObject catalog) {
        if (!catalog.has("head_particles")) return Map.of();
        var entries = catalog.getAsJsonObject("head_particles");
        if (entries.size() > 64) throw new IllegalArgumentException("too many head particle profiles");
        var result = new HashMap<Identifier, List<EquipmentParticleEmitter>>();
        for (var entry : entries.entrySet()) {
            var definitions = entry.getValue().getAsJsonArray();
            if (definitions.isEmpty() || definitions.size() > 4) throw new IllegalArgumentException("invalid head particle count");
            var emitters = new ArrayList<EquipmentParticleEmitter>();
            for (var value : definitions) {
                var row = value.getAsJsonObject();
                var locations = row.getAsJsonArray("offsets");
                if (locations.isEmpty() || locations.size() > 8) throw new IllegalArgumentException("invalid head particle offsets");
                var offsets = new ArrayList<Vec3>();
                for (var location : locations) {
                    var xyz = location.getAsJsonArray();
                    if (xyz.size() != 3) throw new IllegalArgumentException("invalid head particle offset");
                    offsets.add(new Vec3(bounded(xyz.get(0).getAsFloat(), -4, 4),
                            bounded(xyz.get(1).getAsFloat(), -4, 4), bounded(xyz.get(2).getAsFloat(), -4, 4)));
                }
                emitters.add(new EquipmentParticleEmitter(Identifier.parse(row.get("particle").getAsString()),
                        List.copyOf(offsets), bounded(row.get("frequency").getAsFloat(), .0001f, 4),
                        bounded(row.get("minimum_cosine").getAsFloat(), -1, 1),
                        bounded(row.get("chance").getAsFloat(), 0, 1),
                        bounded(row.get("velocity_spread").getAsFloat(), 0, 2)));
            }
            result.put(Identifier.parse(entry.getKey()), List.copyOf(emitters));
        }
        return Map.copyOf(result);
    }

    private static float bounded(float value, float min, float max) {
        if (!Float.isFinite(value) || value < min || value > max) throw new IllegalArgumentException("invalid head particle value");
        return value;
    }

    boolean active(int age) { return Math.cos(age * frequency) >= minimumCosine; }

    static Vec3 origin(Vec3 eye, Vec3 offset, float pitch, float headYaw) {
        return eye.add(offset.xRot((float) Math.toRadians(-pitch)).yRot((float) Math.toRadians(-headYaw)));
    }

    static void tick(Minecraft client, Map<Identifier, List<EquipmentParticleEmitter>> profiles) {
        if (profiles.isEmpty() || !Companion.negotiated() || client.level == null || client.player == null || client.isPaused()) return;
        var random = client.level.getRandom();
        int budget = 4096;
        for (var player : client.level.players()) {
            if (player.isRemoved() || !player.isAlive() || player.distanceToSqr(client.player) > 1024) continue;
            var model = player.getItemBySlot(EquipmentSlot.HEAD).get(DataComponents.ITEM_MODEL);
            var emitters = model == null ? null : profiles.get(model);
            if (emitters == null) continue;
            for (var emitter : emitters) {
                if (!emitter.active(player.tickCount)) continue;
                for (var offset : emitter.offsets()) {
                    if (budget == 0) return;
                    if (random.nextFloat() >= emitter.chance()) continue;
                    var at = origin(player.getEyePosition(), offset, player.getXRot(), player.getYHeadRot());
                    float spread = emitter.velocitySpread();
                    var velocity = new Vec3((random.nextFloat() * 2 - 1) * spread,
                            (random.nextFloat() * 2 - 1) * spread, (random.nextFloat() * 2 - 1) * spread);
                    CustomParticles.emitLocal(client, emitter.particle(), at, velocity, 1);
                    budget--;
                }
            }
        }
    }
}
