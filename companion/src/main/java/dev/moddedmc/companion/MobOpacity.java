package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Optional per-pose opacity on the same tick clock as the model's animation. */
record MobOpacity(float fallback, Map<String, List<Key>> tracks) {
    record Key(int tick, float opacity) {}

    static MobOpacity read(JsonObject layer, Set<String> poses) {
        float fallback = layer.has("opacity") ? opacity(layer.get("opacity")) : 1;
        if (!layer.has("pose_opacity")) return new MobOpacity(fallback, Map.of());
        var entries = layer.getAsJsonObject("pose_opacity").entrySet();
        if (entries.size() > 128) throw new IllegalArgumentException("material pose count");
        var tracks = new HashMap<String, List<Key>>();
        for (var entry : entries) {
            if (!poses.contains(entry.getKey())) throw new IllegalArgumentException("unknown material pose");
            var keys = entry.getValue().getAsJsonArray();
            if (keys.isEmpty() || keys.size() > 64) throw new IllegalArgumentException("material key count");
            var track = new Key[keys.size()];
            for (int i = 0; i < track.length; i++) {
                var key = keys.get(i).getAsJsonArray();
                if (key.size() != 2) throw new IllegalArgumentException("material opacity key");
                double time = key.get(0).getAsDouble();
                int tick = (int) time;
                if (time != tick || tick < 0 || tick > 12000 || (i != 0 && tick <= track[i - 1].tick()))
                    throw new IllegalArgumentException("material key time");
                track[i] = new Key(tick, opacity(key.get(1)));
            }
            tracks.put(entry.getKey(), List.of(track));
        }
        return new MobOpacity(fallback, Map.copyOf(tracks));
    }

    private static float opacity(JsonElement value) {
        float f = value.getAsFloat();
        if (!Float.isFinite(f) || f < 0 || f > 1) throw new IllegalArgumentException("material opacity");
        return f;
    }

    int alpha(String pose, float age) {
        var track = tracks.get(pose);
        if (track == null) return (int) (fallback * 255);
        int tick = (int) age;
        var previous = track.getFirst();
        if (tick <= previous.tick()) return (int) (previous.opacity() * 255);
        for (int i = 1; i < track.size(); i++) {
            var next = track.get(i);
            if (tick < next.tick()) {
                float t = (float) (tick - previous.tick()) / (next.tick() - previous.tick());
                return (int) (255 * (previous.opacity() + t * (next.opacity() - previous.opacity())));
            }
            previous = next;
        }
        return (int) (previous.opacity() * 255);
    }
}
