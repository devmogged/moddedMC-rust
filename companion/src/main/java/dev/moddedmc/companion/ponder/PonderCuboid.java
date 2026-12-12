package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import net.minecraft.util.Mth;
import org.joml.Vector3f;

import java.util.List;

/** A scene-local cuboid whose dimensions grow with block-entity data. */
final class PonderCuboid {
    private final Vector3f center, size, growth;
    private final String deltaKey;
    private final float decay, maximum;
    private final int color;
    private float value;

    PonderCuboid(JsonObject json) {
        center = PonderScene.vec(json, "center");
        size = dimensions(json, "size");
        growth = dimensions(json, "growth");
        deltaKey = json.get("value_delta").getAsString();
        decay = json.get("decay").getAsFloat();
        maximum = json.get("maximum").getAsFloat();
        long argb = json.get("argb").getAsLong();
        if (!center.isFinite() || deltaKey.isBlank() || !Float.isFinite(decay) || decay < 0
                || !Float.isFinite(maximum) || maximum <= 0 || argb < 0 || argb > 0xFFFFFFFFL) {
            throw new IllegalArgumentException("Invalid Ponder cuboid animation");
        }
        color = (int) argb;
    }

    private static Vector3f dimensions(JsonObject json, String key) {
        Vector3f dimensions = PonderScene.vec(json, key);
        if (!dimensions.isFinite() || dimensions.x < 0 || dimensions.y < 0 || dimensions.z < 0) {
            throw new IllegalArgumentException("Invalid Ponder cuboid " + key);
        }
        return dimensions;
    }

    void tick() {
        value = Mth.clamp(value - decay, 0, maximum);
    }

    void update(JsonObject data) {
        if (!data.has(deltaKey)) return;
        float next = value + data.get(deltaKey).getAsFloat();
        if (!Float.isFinite(next)) throw new IllegalArgumentException("Invalid Ponder cuboid delta");
        value = next;
    }

    boolean isVisible() {
        return value > 0;
    }

    PonderRenderer.Cuboid draw(List<Integer> block, PonderWire.Placement placement) {
        var worldCenter = placement.tip(new Vector3f(center).add(placement.original()));
        return new PonderRenderer.Cuboid(block, worldCenter, new Vector3f(size).fma(value, growth),
                placement.rotation(), color, value);
    }
}
