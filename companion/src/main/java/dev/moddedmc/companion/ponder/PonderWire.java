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

    record Link(Endpoint from, Endpoint to, float distance, Identifier texture, @Nullable Catenary catenary) {
        @Nullable Mesh resolve(Map<Long, Placement> visible) {
            Placement a = visible.get(from.block()), b = visible.get(to.block());
            if (a == null || b == null) return null;
            Vector3f start = a.tip(from.point()), end = b.tip(to.point());
            return new Mesh(start, end, catenary == null ? distance : start.distance(end), texture, catenary);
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

    record Catenary(int maxLength, int sectionsPerBlock) {
        private static final float SAG_FACTOR = 0.9f;
        private static final float HALF_THICKNESS = 0.015f;
        private static final int MAX_SECTIONS = 8192;

        Catenary {
            if (maxLength <= 0 || sectionsPerBlock <= 0 || sectionLimit(maxLength, sectionsPerBlock) > MAX_SECTIONS) {
                throw new IllegalArgumentException("Invalid Ponder catenary dimensions");
            }
        }

        private static int sectionLimit(float length, int density) {
            return (int) Math.ceil(length * (float) Math.sqrt(3) * density);
        }

        List<Quad> quads(Vector3f from, Vector3f delta) {
            float distance = delta.length();
            int sections = Math.min((int) Math.ceil(distance * sectionsPerBlock), sectionLimit(maxLength, sectionsPerBlock));
            float step = 1f / sectionsPerBlock;
            var direction = delta.div(distance);
            float horizontal = (float) Math.hypot(direction.x, direction.z);
            var up = Math.abs(direction.x) <= 0.01f && Math.abs(direction.z) <= 0.01f
                    ? new Vector3f(1, 0, 0)
                    : new Vector3f(-direction.x * direction.y / horizontal, horizontal,
                            -direction.z * direction.y / horizontal);
            var right = new Vector3f(up).cross(direction);
            var firstSide = new Vector3f(right).mul(HALF_THICKNESS).fma(-HALF_THICKNESS, up);
            var secondSide = new Vector3f(right).mul(HALF_THICKNESS).fma(HALF_THICKNESS, up);
            double sag = (double) distance / maxLength * SAG_FACTOR * Math.abs(up.y);
            List<Quad> result = new ArrayList<>(2 * sections);
            Vector3f first = from;
            for (int section = 1; section <= sections; section++) {
                float height = (float) ((Math.cosh(2.0 * section / sections - 1.0) - Math.cosh(1.0)) * sag);
                var last = new Vector3f(from).fma(section * step, direction).fma(height, up);
                float v = section % 2 == 0 ? 0.5f : 0;
                result.add(strip(first, last, firstSide, v));
                result.add(strip(first, last, secondSide, v));
                first = last;
            }
            return List.copyOf(result);
        }

        private static Quad strip(Vector3f first, Vector3f last, Vector3f side, float v) {
            var left = new Vector3f(first).add(side);
            var right = new Vector3f(first).sub(side);
            var endRight = new Vector3f(last).sub(side);
            var endLeft = new Vector3f(last).add(side);
            var normal = new Vector3f(right).sub(left).cross(new Vector3f(endRight).sub(left)).normalize();
            return new Quad(List.of(new Vertex(left, 0, v + 0.5f), new Vertex(right, 0, v),
                    new Vertex(endRight, 1, v), new Vertex(endLeft, 1, v + 0.5f)), normal);
        }
    }

    record Mesh(Vector3f from, Vector3f to, float distance, Identifier texture, @Nullable Catenary catenary) {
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
            if (catenary != null) return catenary.quads(from, delta);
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
