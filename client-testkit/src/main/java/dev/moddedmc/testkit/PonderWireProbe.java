package dev.moddedmc.testkit;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import java.lang.reflect.Method;

/** Samples actual Ponder wire geometry after the GUI picture-in-picture pass completes. */
public final class PonderWireProbe {
    public interface Installed {}
    private static boolean watching;
    private static JsonObject pending, completed;
    private static Method observation;

    private PonderWireProbe() {}

    static boolean installed() {
        try {
            Class<?> renderer = Class.forName("dev.moddedmc.companion.ponder.PonderRenderer");
            observation = Class.forName("dev.moddedmc.companion.ponder.PonderRenderer$State")
                    .getDeclaredMethod("wireObservation");
            return Installed.class.isAssignableFrom(renderer) && observation.trySetAccessible();
        } catch (ReflectiveOperationException e) {
            return false;
        }
    }

    static void start() { pending = completed = null; watching = true; }
    static void stop() { watching = false; pending = completed = null; }

    public static void submitted(Object state) {
        if (!watching) return;
        try {
            pending = Wire.GSON.toJsonTree(observation.invoke(state)).getAsJsonObject();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException("Cannot observe Ponder wire submission", e);
        }
    }

    public static void frameCompleted() {
        if (watching && pending != null) completed = pending;
        pending = null;
    }

    static JsonObject sample() { return completed; }

    static boolean matches(JsonObject frame, JsonObject expected) {
        if (frame == null || !frame.get("scene").equals(expected.get("scene"))) return false;
        float tick = frame.get("tick").getAsFloat();
        if (expected.has("min_tick") && tick < expected.get("min_tick").getAsFloat()) return false;
        if (expected.has("max_tick") && tick > expected.get("max_tick").getAsFloat()) return false;
        JsonArray actual = frame.getAsJsonArray("links"), links = expected.getAsJsonArray("links");
        if (actual.size() != links.size()) return false;
        boolean[] used = new boolean[actual.size()];
        for (var link : links) {
            var target = link.getAsJsonObject();
            boolean found = false;
            for (int i = 0; i < actual.size(); i++) {
                if (used[i]) continue;
                if (matchesLink(actual.get(i).getAsJsonObject(), target)) {
                    used[i] = found = true;
                    break;
                }
            }
            if (!found) return false;
        }
        return true;
    }

    private static boolean matchesLink(JsonObject actual, JsonObject target) {
        if (!actual.get("texture").equals(target.get("texture")) || !actual.get("quads").equals(target.get("quads"))) return false;
        var from = actual.getAsJsonArray("from");
        var to = actual.getAsJsonArray("to");
        var wantedFrom = target.getAsJsonArray("from");
        var wantedTo = target.getAsJsonArray("to");
        float offset = from.get(1).getAsFloat() - wantedFrom.get(1).getAsFloat();
        float min = target.has("min_offset_y") ? target.get("min_offset_y").getAsFloat() : -1e-4f;
        float max = target.has("max_offset_y") ? target.get("max_offset_y").getAsFloat() : 1e-4f;
        if (offset < min || offset > max) return false;
        for (int axis = 0; axis < 3; axis++) {
            float shift = axis == 1 ? offset : 0;
            if (Math.abs(from.get(axis).getAsFloat() - wantedFrom.get(axis).getAsFloat() - shift) > 1e-4f
                    || Math.abs(to.get(axis).getAsFloat() - wantedTo.get(axis).getAsFloat() - shift) > 1e-4f) return false;
        }
        return true;
    }
}
