package dev.moddedmc.companion.ponder;

import net.minecraft.resources.Identifier;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/** A saved scene link and the crossed strips drawn between its rendered sockets. */
final class PonderWire {
    private static final int SECTIONS = 24;

    record Endpoint(long block, Vector3f point) {}

    record Placement(Vector3f original, Vector3f position, @Nullable Quaternionf rotation,
                     @Nullable Vector3f pivot) {
        Vector3f tip(Vector3f point) {
            var result = new Vector3f(point).sub(original).add(position);
            if (rotation != null && pivot != null) result.sub(pivot).rotate(rotation).add(pivot);
            return result;
        }
    }

    record Link(Endpoint from, Endpoint to, float distance, Identifier texture) {
        @Nullable Mesh resolve(Map<Long, Placement> visible) {
            Placement a = visible.get(from.block()), b = visible.get(to.block());
            if (a == null || b == null) return null;
            return new Mesh(a.tip(from.point()), b.tip(to.point()), distance, texture);
        }
    }

    record Vertex(Vector3f position, float u, float v) {}
    record Quad(List<Vertex> vertices, Vector3f normal) {}

    /** The exact geometry passed to the picture-in-picture collector. */
    record Draw(Mesh mesh, List<Quad> quads) {
        Map<String, Object> observation() {
            return Map.of("from", xyz(mesh.from()), "to", xyz(mesh.to()), "distance", mesh.distance(),
                    "texture", mesh.texture().toString(), "quads", quads.size(),
                    "vertices", quads.stream().map(quad -> quad.vertices().stream().map(v ->
                            List.of(v.position().x, v.position().y, v.position().z, v.u(), v.v())).toList()).toList());
        }

        private static List<Float> xyz(Vector3f v) { return List.of(v.x, v.y, v.z); }
    }

    record Mesh(Vector3f from, Vector3f to, float distance, Identifier texture) {
        Vector3f center(int section) {
            double t = section / (double) SECTIONS;
            double x = to.x - from.x, y = to.y - from.y, z = to.z - from.z;
            double rise = y > 0 ? y * t * t : y - y * (1 - t) * (1 - t);
            return new Vector3f((float) (from.x + x * t),
                    (float) (from.y + rise - Math.sin(Math.PI * t) * 0.5 * distance / 16),
                    (float) (from.z + z * t));
        }

        List<Quad> quads() {
            var delta = new Vector3f(to).sub(from);
            if (!delta.isFinite() || delta.lengthSquared() < 1e-12f) return List.of();
            boolean vertical = Math.abs(delta.x) + Math.abs(delta.z) < Math.abs(delta.y);
            double horizontal = Math.hypot(delta.x, delta.z);
            float ox = horizontal > 1e-9 ? (float) (delta.z / horizontal * 0.0125) : 0;
            float oz = horizontal > 1e-9 ? (float) (delta.x / horizontal * 0.0125) : 0;
            List<Quad> result = new ArrayList<>(2 * SECTIONS);
            for (int strip = 0; strip < 2; strip++) {
                for (int i = 0; i < SECTIONS; i++) {
                    Vector3f[] first = ends(center(i), strip, vertical, ox, oz);
                    Vector3f[] next = ends(center(i + 1), strip, vertical, ox, oz);
                    var normal = new Vector3f(first[1]).sub(first[0])
                            .cross(new Vector3f(next[1]).sub(first[0]));
                    if (normal.lengthSquared() < 1e-12f) continue;
                    float u = shade(i), nextU = shade(i + 1);
                    result.add(new Quad(List.of(new Vertex(first[0], u, 0), new Vertex(first[1], u, 1),
                            new Vertex(next[1], nextU, 1), new Vertex(next[0], nextU, 0)), normal.normalize()));
                }
            }
            return List.copyOf(result);
        }

        private static Vector3f[] ends(Vector3f center, int strip, boolean vertical, float ox, float oz) {
            if (vertical) {
                float z = strip == 0 ? -0.015f : 0.015f;
                return new Vector3f[]{new Vector3f(center).add(-0.015f, 0, z),
                        new Vector3f(center).add(0.015f, 0, -z)};
            }
            float height = strip == 0 ? 0.025f : 0;
            return new Vector3f[]{new Vector3f(center).add(ox, 0.025f - height, -oz),
                    new Vector3f(center).add(-ox, height, oz)};
        }

        private static float shade(int section) { return section % 2 == 0 ? 0.75f : 0.25f; }
    }
}
