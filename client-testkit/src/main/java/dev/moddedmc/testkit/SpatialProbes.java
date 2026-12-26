package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.debug.DebugScreenEntries;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.monster.zombie.ZombieVillager;
import net.minecraft.world.entity.npc.villager.VillagerDataHolder;
import net.minecraft.world.phys.*;
import java.util.List;
import java.util.Locale;

/** Read-only observations of live client geometry and the game's completed pick. */
public final class SpatialProbes {
    private SpatialProbes() {}
    private static HitResult picked;
    private static Vec3 origin;

    public static void recordPick(Minecraft mc, float partialTick) {
        Entity camera = mc.getCameraEntity();
        picked = mc.level != null && mc.player != null && camera != null ? mc.hitResult : null;
        origin = picked != null ? camera.getEyePosition(partialTick) : null;
    }

    static List<Double> vector(Vec3 v) { return List.of(v.x, v.y, v.z); }

    static JsonObject box(AABB b) {
        return Wire.object("min", List.of(b.minX, b.minY, b.minZ),
            "max", List.of(b.maxX, b.maxY, b.maxZ));
    }

    // Client-only displays have transient IDs that cannot be addressed by server commands.
    static Entity uniqueEntityInCell(Minecraft mc, BlockPos pos, String type) {
        Entity found = null;
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (entity.isRemoved() || !entity.blockPosition().equals(pos)
                    || !type.equals(BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType()).toString())) continue;
            if (found != null) return null;
            found = entity;
        }
        return found;
    }

    // Failure-only evidence for an exact cell selector; the selector itself remains unchanged.
    static JsonObject entityCellDiagnostic(Minecraft mc, BlockPos pos, String type) {
        record Nearby(Entity entity, double distanceSquared) {}
        var nearest = new java.util.ArrayList<Nearby>(8);
        int exactCell = 0;
        int nearby = 0;
        if (mc.level != null) {
            for (Entity entity : mc.level.entitiesForRendering()) {
                if (entity.isRemoved() || !type.equals(BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType()).toString())) continue;
                if (entity.blockPosition().equals(pos)) exactCell++;
                var at = entity.position();
                double dx = at.x - (pos.getX() + 0.5);
                double dy = at.y - (pos.getY() + 0.5);
                double dz = at.z - (pos.getZ() + 0.5);
                double distance = dx * dx + dy * dy + dz * dz;
                if (!Double.isFinite(distance) || distance > 64.0 * 64.0) continue;
                nearby++;
                int index = 0;
                while (index < nearest.size() && nearest.get(index).distanceSquared() <= distance) index++;
                if (index >= 8) continue;
                nearest.add(index, new Nearby(entity, distance));
                if (nearest.size() > 8) nearest.remove(8);
            }
        }
        var samples = new com.google.gson.JsonArray();
        for (Nearby candidate : nearest) {
            Entity entity = candidate.entity();
            samples.add(Wire.object("uuid", entity.getUUID().toString(), "id", entity.getId(),
                "pos", vector(entity.position())));
        }
        return Wire.object("cell", List.of(pos.getX(), pos.getY(), pos.getZ()), "carrier", type,
            "level_present", mc.level != null, "same_cell_count", exactCell,
            "nearby_count", nearby, "radius", 64, "nearest", samples);
    }

    static JsonObject bounds(Minecraft mc, Entity entity) {
        AABB b = entity.getBoundingBox();
        float partial = mc.getDeltaTracker().getGameTimeDeltaPartialTick(!mc.level.tickRateManager().isEntityFrozen(entity));
        // Same position interpolation as EntityHitboxDebugRenderer.showHitboxes.
        AABB outline = b.move(entity.getPosition(partial).subtract(entity.position()));
        String carrier = BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType()).toString();
        String logical = carrier;
        try {
            var presentation = Class.forName("dev.moddedmc.companion.MobPresentation");
            logical = presentation.getMethod("registryIdentity", Entity.class).invoke(null, entity).toString();
        } catch (ReflectiveOperationException ignored) {
            // The same testkit also runs on stock/reference clients.
        }
        var result = Wire.object("entity", entity.getUUID().toString(), "runtime_id", entity.getId(),
            "carrier_type", carrier, "logical_type", logical,
            "pos", vector(entity.position()),
            "position_x", entity.position().x, "position_y", entity.position().y,
            "position_z", entity.position().z, "on_ground", entity.onGround(),
            "bounds", box(b), "outline_bounds", box(outline),
            "width", b.getXsize(), "height", b.getYsize(), "depth", b.getZsize(),
            "eye_height", entity.getEyeHeight(), "pick_radius", entity.getPickRadius(),
            "pickable", entity.isPickable(), "debug_hitboxes",
            mc.debugEntries.isCurrentlyEnabled(DebugScreenEntries.ENTITY_HITBOXES));
        if (entity instanceof LivingEntity living) {
            result.addProperty("health", living.getHealth());
            result.addProperty("body_yaw", living.yBodyRot);
            result.addProperty("head_yaw", living.getYHeadRot());
            result.addProperty("scale", living.getScale());
            result.addProperty("baby", living.isBaby());
        }
        if (entity instanceof VillagerDataHolder villager)
            result.addProperty("profession_level", villager.getVillagerData().level());
        if (entity instanceof ZombieVillager zombie)
            result.addProperty("converting", zombie.isConverting());
        return result;
    }

    static JsonObject target(Minecraft mc) {
        return target(mc.hitResult, hasPick(mc) ? origin : null);
    }

    static boolean hasPick(Minecraft mc) {
        return mc.level != null && mc.player != null && picked != null && mc.hitResult == picked && origin != null;
    }

    static JsonObject target(HitResult hit, Vec3 start) {
        if (hit == null || hit.getType() == HitResult.Type.MISS) return null;
        Vec3 location = hit.getLocation();
        JsonObject result = Wire.object("type", hit.getType().name().toLowerCase(Locale.ROOT),
            "pos", vector(location), "distance", start == null ? null : start.distanceTo(location),
            "face", null);
        if (hit instanceof BlockHitResult block) {
            var p = block.getBlockPos();
            result.add("block_pos", Wire.GSON.toJsonTree(List.of(p.getX(), p.getY(), p.getZ())));
            result.addProperty("face", block.getDirection().name().toLowerCase(Locale.ROOT));
        } else if (hit instanceof EntityHitResult entity) {
            result.addProperty("entity", entity.getEntity().getUUID().toString());
        }
        return result;
    }
}
