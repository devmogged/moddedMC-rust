package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.debug.DebugScreenEntries;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.entity.Entity;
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
        return Wire.object("entity", entity.getUUID().toString(), "runtime_id", entity.getId(),
            "carrier_type", carrier, "logical_type", logical,
            "pos", vector(entity.position()), "bounds", box(b), "outline_bounds", box(outline),
            "width", b.getXsize(), "height", b.getYsize(), "depth", b.getZsize(),
            "eye_height", entity.getEyeHeight(), "pick_radius", entity.getPickRadius(),
            "pickable", entity.isPickable(), "debug_hitboxes",
            mc.debugEntries.isCurrentlyEnabled(DebugScreenEntries.ENTITY_HITBOXES));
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
