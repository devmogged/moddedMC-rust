package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.Set;
import net.minecraft.resources.Identifier;

record MobAmbientEmitter(Identifier particle, String sizePart, float sizeOffset, float spreadOffset) {
    static MobAmbientEmitter parse(JsonObject json, Set<String> parts) {
        var id = Identifier.parse(json.get("particle").getAsString());
        String part = json.get("size_part").getAsString();
        if (!parts.contains(part)) throw new IllegalArgumentException("ambient size part");
        return new MobAmbientEmitter(id, part, bounded(json, "size_offset"), bounded(json, "spread_offset"));
    }

    private static float bounded(JsonObject json, String key) {
        var value = json.get(key);
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("ambient " + key);
        float number = value.getAsFloat();
        if (!Float.isFinite(number) || Math.abs(number) > 32)
            throw new IllegalArgumentException("ambient " + key);
        return number;
    }

    float size(float uv) { return uv + sizeOffset; }

    int count(float size) {
        return Float.isFinite(size) && size > 0 && size <= 32 && width(size) > 0 && width(size) <= 32
                ? (int) Math.ceil(size) : 0;
    }

    float width(float size) { return size + spreadOffset; }
}
