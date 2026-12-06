package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.Arrays;
import java.util.Map;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;

/** Observes the same geometry/light inputs submitted to the real renderer. */
public final class PrivateMeshProbe {
    public interface Installed {}
    private static Identifier key;
    private static Map<String, Object> pending;
    private static JsonObject completed;
    private static boolean intermediate;

    private PrivateMeshProbe() {}

    static boolean installed() {
        try {
            return Installed.class.isAssignableFrom(Class.forName(
                    "dev.moddedmc.companion.PrivateMeshes$Frame"));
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
        completed = null;
        intermediate = false;
    }

    public static boolean watching(Identifier id) {
        return key != null && key.equals(id);
    }

    public static void submitted(Map<String, Object> mesh) {
        pending = mesh;
        intermediate |= Boolean.TRUE.equals(mesh.get("intermediate"));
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
            boolean paired = packed.length % 2 == 0;
            for (int i = 0; i + 1 < packed.length; i += 2)
                paired &= Arrays.equals(packed[i], packed[i + 1])
                        && packed[i][0] == packed[i][1] && packed[i][2] == packed[i][3];
            completed = Wire.object("key", key.toString(), "count", 1, "mesh", pending,
                    "min_sky_light", minSky, "max_sky_light", maxSky,
                    "min_block_light", minBlock, "max_block_light", maxBlock,
                    "observed_intermediate", intermediate, "paired_strip_light", paired,
                    "varying_light", minSky != maxSky || minBlock != maxBlock);
        }
        pending = null;
    }

    static JsonObject sample() { return completed; }
}
