package dev.moddedmc.testkit;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.lang.reflect.Method;

/** Samples actual Ponder submissions after the GUI picture-in-picture pass completes. */
public final class PonderWireProbe {
    public interface Installed {}
    private static boolean watching;
    private static JsonObject pending, completed;
    private static Method observation;

    private PonderWireProbe() {}

    static boolean installed(boolean parts) {
        try {
            Class<?> renderer = Class.forName("dev.moddedmc.companion.ponder.PonderRenderer");
            observation = Class.forName("dev.moddedmc.companion.ponder.PonderRenderer$State")
                    .getDeclaredMethod(parts ? "partObservation" : "wireObservation");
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
            throw new IllegalStateException("Cannot observe Ponder submission", e);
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
        if (expected.has("links") && !matchesList(frame.getAsJsonArray("links"), expected.getAsJsonArray("links"), true, PonderWireProbe::matchesLink)) return false;
        if (expected.has("parts") && !matchesList(frame.getAsJsonArray("parts"), expected.getAsJsonArray("parts"), true, PonderWireProbe::matchesPart)) return false;
        if (expected.has("contains_parts") && !matchesList(frame.getAsJsonArray("parts"), expected.getAsJsonArray("contains_parts"), false, PonderWireProbe::matchesPart)) return false;
        if (expected.has("effects")) {
            var actual = frame.getAsJsonArray("effects");
            if (expected.has("effect_kinds")) {
                var kinds = expected.getAsJsonArray("effect_kinds").asList();
                var filtered = new JsonArray();
                for (var effect : actual)
                    if (kinds.contains(effect.getAsJsonObject().get("kind"))) filtered.add(effect);
                actual = filtered;
            }
            if (!matchesList(actual, expected.getAsJsonArray("effects"), true, PonderWireProbe::matchesFields)) return false;
        }
        return expected.has("links") || expected.has("parts") || expected.has("contains_parts") || expected.has("effects");
    }

    private static boolean matchesList(JsonArray actual, JsonArray targets, boolean exact,
                                       java.util.function.BiPredicate<JsonObject, JsonObject> match) {
        if (actual == null || actual.size() < targets.size() || exact && actual.size() != targets.size()) return false;
        boolean[] used = new boolean[actual.size()];
        for (var link : targets) {
            var target = link.getAsJsonObject();
            boolean found = false;
            for (int i = 0; i < actual.size(); i++) {
                if (used[i]) continue;
                if (match.test(actual.get(i).getAsJsonObject(), target)) {
                    used[i] = found = true;
                    break;
                }
            }
            if (!found) return false;
        }
        return true;
    }

    private static boolean matchesPart(JsonObject actual, JsonObject target) {
        if (actual.get("empty").getAsBoolean()) return false;
        String sprite = actual.get("sprite").getAsString();
        if (sprite.isEmpty() || sprite.equals("minecraft:missingno")) return false;
        return matchesFields(actual, target);
    }

    private static boolean matchesFields(JsonObject actual, JsonObject target) {
        for (var field : target.entrySet()) {
            if (field.getKey().equals("ranges")) {
                for (var range : field.getValue().getAsJsonObject().entrySet()) {
                    var value = actual.get(range.getKey());
                    if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) return false;
                    double n = value.getAsDouble();
                    var limits = range.getValue().getAsJsonArray();
                    if (!Double.isFinite(n) || n < limits.get(0).getAsDouble() || n > limits.get(1).getAsDouble()) return false;
                }
            } else if (!matchesValue(actual.get(field.getKey()), field.getValue())) return false;
        }
        return true;
    }

    private static boolean matchesValue(JsonElement actual, JsonElement expected) {
        if (actual == null) return false;
        if (actual.isJsonArray() && expected.isJsonArray()) {
            var a = actual.getAsJsonArray();
            var b = expected.getAsJsonArray();
            if (a.size() != b.size()) return false;
            for (int i = 0; i < a.size(); i++) if (!matchesValue(a.get(i), b.get(i))) return false;
            return true;
        }
        if (actual.isJsonPrimitive() && expected.isJsonPrimitive()
                && actual.getAsJsonPrimitive().isNumber() && expected.getAsJsonPrimitive().isNumber()) {
            double n = actual.getAsDouble();
            return Double.isFinite(n) && Math.abs(n - expected.getAsDouble()) <= 1e-4;
        }
        return actual.equals(expected);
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
