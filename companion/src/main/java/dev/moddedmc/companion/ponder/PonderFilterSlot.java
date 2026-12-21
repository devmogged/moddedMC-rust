package dev.moddedmc.companion.ponder;

import net.minecraft.core.Direction;
import net.minecraft.util.Mth;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.List;
import java.util.Map;

/** The face-aligned outline shown by Ponder's filter-slot instruction. */
record PonderFilterSlot(int start, int ticks, Vector3f center, Vector3f plane) {
    private static final float FACE_INSET = 0.0234375f;
    private static final float HALF_EXTENT = 0.0859375f;
    private static final float OUTLINE_INFLATION = 0.0078125f;
    private static final float LINE_WIDTH = 1f / 15f;
    private static final int FADE_TICKS = 8;
    private static final int WHITE = 0xEEEEEE;

    static PonderFilterSlot at(int start, int ticks, Vector3f point, Direction face) {
        var normal = new Vector3f(face.getUnitVec3f());
        return new PonderFilterSlot(start, ticks, new Vector3f(point).fma(-FACE_INSET, normal),
                new Vector3f(1).sub(normal.absolute()));
    }

    record Highlight(Vector3f center, Vector3f extent, float lineWidth, float alpha) {
        int color() { return ((int) (255 * alpha) << 24) | WHITE; }

        Map<String, Object> observation() {
            return Map.of("kind", "filter_slot", "center", List.of(center.x, center.y, center.z),
                    "extent", List.of(extent.x, extent.y, extent.z), "alpha", alpha, "width", lineWidth);
        }
    }

    @Nullable Highlight sample(float time) {
        float age = time - start;
        if (age < 0 || ticks <= 0) return null;
        // The outliner keeps the last box alive for one tick, then cubes its linear fade.
        float fade = 1 - Math.clamp((age - ticks - 1) / FADE_TICKS, 0, 1);
        float alpha = fade * fade * fade;
        if (alpha < 0.125f) return null;

        // The first instruction targets a point. The next targets the expanded box, which chases at 0.5 per tick.
        float elapsed = Math.max(0, age - 2);
        int whole = (int) elapsed;
        float previous = 1 - Math.scalb(1f, -whole);
        float next = 1 - Math.scalb(1f, -whole - 1);
        float radius = HALF_EXTENT * Mth.lerp(elapsed - whole, previous, next);
        var extent = new Vector3f(plane).mul(radius).add(OUTLINE_INFLATION, OUTLINE_INFLATION, OUTLINE_INFLATION);
        return new Highlight(center, extent, LINE_WIDTH * alpha, alpha);
    }
}
