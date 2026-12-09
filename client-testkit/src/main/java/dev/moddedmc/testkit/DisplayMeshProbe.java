package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.*;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Display;

/** Samples only mesh submissions made during normal world rendering. */
public final class DisplayMeshProbe {
    private DisplayMeshProbe() {}

    // The optional companion mixin implements this marker. An older companion
    // must never satisfy even a zero-count assertion.
    public interface Installed {}
    private static BlockPos pos;
    private static Identifier model;
    private static Identifier carrierModel;
    private static int radius;
    private static final Map<UUID, List<Map<String, Object>>> pending = new LinkedHashMap<>();
    private static JsonObject completed;

    static boolean installed() {
        try {
            return Installed.class.isAssignableFrom(Class.forName(
                "dev.moddedmc.companion.rig.DisplayMeshes$Frame"));
        } catch (ClassNotFoundException e) {
            return false;
        }
    }

    static void start(BlockPos position, Identifier id, Identifier carrier, int displayRadius) {
        stop();
        pos = position;
        model = id;
        carrierModel = carrier;
        radius = displayRadius;
    }

    static void stop() {
        pos = null;
        model = null;
        carrierModel = null;
        radius = 0;
        pending.clear();
        completed = null;
    }

    public static boolean watching(BlockPos position, Identifier id) {
        return pos != null && matchesPosition(position) && model.equals(id);
    }

    private static boolean matchesPosition(BlockPos position) {
        double x = (double) pos.getX() - position.getX();
        double y = (double) pos.getY() - position.getY();
        double z = (double) pos.getZ() - position.getZ();
        return x * x + y * y + z * z <= radius * radius;
    }

    public static void submitted(UUID entity, List<Map<String, Object>> layers) {
        pending.put(entity, layers);
    }

    public static void frameCompleted(boolean renderLevel) {
        if (pos == null) return;
        var level = Minecraft.getInstance().level;
        if (!renderLevel || level == null || !level.hasChunkAt(pos)) {
            completed = null;
        } else {
            var meshes = new TreeMap<String, Object>();
            int carriers = 0;
            for (var entity : level.entitiesForRendering()) {
                if (!(entity instanceof Display.ItemDisplay display) || entity.isRemoved()
                        || !matchesPosition(entity.blockPosition())) continue;
                var state = display.itemRenderState();
                if (state == null || !carrierModel.equals(state.itemStack().get(DataComponents.ITEM_MODEL))) continue;
                carriers++;
                var layers = pending.get(entity.getUUID());
                if (layers != null && !layers.isEmpty())
                    meshes.put(entity.getUUID().toString(), layers);
            }
            completed = Wire.object("model", model.toString(), "count", meshes.size(),
                "carriers", carriers, "meshes", meshes, "client_tick", Observations.clientTick());
        }
        pending.clear();
    }

    static JsonObject sample() { return completed; }

    static boolean varyingLight(JsonObject observed) {
        Integer first = null;
        for (var mesh : observed.getAsJsonObject("meshes").entrySet()) {
            for (var layerValue : mesh.getValue().getAsJsonArray()) {
                var layer = layerValue.getAsJsonObject();
                if (layer.get("full_bright").getAsBoolean()) continue;
                int light = layer.get("packed_light").getAsInt();
                if (first == null) first = light;
                else if (first != light) return true;
            }
        }
        return false;
    }

    /** Same entity/layer, and a different completed client tick. */
    static boolean uvChanged(JsonObject before, JsonObject after) {
        if (after.get("client_tick").getAsLong() <= before.get("client_tick").getAsLong()) return false;
        var oldMeshes = before.getAsJsonObject("meshes");
        var newMeshes = after.getAsJsonObject("meshes");
        if (!oldMeshes.keySet().equals(newMeshes.keySet())) return false;
        boolean changed = false;
        for (String entity : oldMeshes.keySet()) {
            var oldLayers = oldMeshes.getAsJsonArray(entity);
            var newLayers = newMeshes.getAsJsonArray(entity);
            if (oldLayers.size() != newLayers.size()) return false;
            for (int i = 0; i < oldLayers.size(); i++) {
                var oldLayer = oldLayers.get(i).getAsJsonObject();
                var newLayer = newLayers.get(i).getAsJsonObject();
                for (String field : List.of("texture", "quads", "full_bright"))
                    if (!oldLayer.get(field).equals(newLayer.get(field))) return false;
                var oldUV = oldLayer.getAsJsonArray("uv");
                var newUV = newLayer.getAsJsonArray("uv");
                for (int axis = 0; axis < 2; axis++)
                    changed |= Math.abs(oldUV.get(axis).getAsDouble()
                        - newUV.get(axis).getAsDouble()) > 0.0001;
            }
        }
        return changed;
    }
}
