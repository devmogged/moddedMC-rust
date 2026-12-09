package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.Map;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;

/** Read-only observation of public geometry actually submitted in a completed world frame. */
public final class WorldMeshProbe {
    public interface Installed {}
    private static Identifier key;
    private static Map<String, Object> pending;
    private static int pendingCount;
    private static JsonObject completed;

    private WorldMeshProbe() {}

    static boolean installed() {
        try {
            return Installed.class.isAssignableFrom(Class.forName("dev.moddedmc.companion.WorldMeshes$Frame"));
        } catch (ClassNotFoundException e) {
            return false;
        }
    }

    static void start(Identifier id) {
        stop();
        key = id;
    }

    static void stop() {
        key = null;
        pending = null;
        pendingCount = 0;
        completed = null;
    }

    public static boolean watching(Identifier id) {
        return key != null && key.equals(id);
    }

    public static void submitted(Map<String, Object> mesh) {
        pending = mesh;
        pendingCount++;
    }

    public static void frameCompleted(boolean renderLevel) {
        if (key == null) return;
        if (!renderLevel) completed = null;
        else if (pending == null) completed = Wire.object("key", key.toString(), "count", 0);
        else {
            int minSky = 15, maxSky = 0, minBlock = 15, maxBlock = 0;
            var packed = (int[][]) pending.get("packed_light");
            for (var quad : packed)
                for (var light : quad) {
                    minSky = Math.min(minSky, LightCoordsUtil.sky(light));
                    maxSky = Math.max(maxSky, LightCoordsUtil.sky(light));
                    minBlock = Math.min(minBlock, LightCoordsUtil.block(light));
                    maxBlock = Math.max(maxBlock, LightCoordsUtil.block(light));
                }
            completed = Wire.object("key", key.toString(), "count", pendingCount, "mesh", pending,
                    "min_sky_light", minSky, "max_sky_light", maxSky,
                    "min_block_light", minBlock, "max_block_light", maxBlock,
                    "varying_light", minSky != maxSky || minBlock != maxBlock);
        }
        pending = null;
        pendingCount = 0;
    }

    static JsonObject sample() { return completed; }
}
