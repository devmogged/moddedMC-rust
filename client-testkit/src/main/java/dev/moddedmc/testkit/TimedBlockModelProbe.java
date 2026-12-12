package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.Map;
import net.minecraft.core.BlockPos;

/** Observes only the model submitted for the watched cell in a completed frame. */
public final class TimedBlockModelProbe {
    public interface Installed {}
    private static BlockPos pos;
    private static Map<String, Object> pending;
    private static int count;
    private static JsonObject completed;

    private TimedBlockModelProbe() {}

    static boolean installed() {
        try {
            return Installed.class.isAssignableFrom(Class.forName("dev.moddedmc.companion.TimedBlockModels$Frame"));
        } catch (ClassNotFoundException e) { return false; }
    }

    static void start(BlockPos target) { stop(); pos = target; }
    static void stop() { pos = null; pending = null; count = 0; completed = null; }
    public static boolean watching(BlockPos target) { return target.equals(pos); }
    public static void submitted(Map<String, Object> model) { pending = model; count++; }
    public static void frameCompleted(boolean renderLevel) {
        if (pos == null) return;
        completed = renderLevel ? pending == null ? Wire.object("count", 0)
                : Wire.object("count", count, "model", pending) : null;
        pending = null;
        count = 0;
    }
    static JsonObject sample() { return completed; }
}
