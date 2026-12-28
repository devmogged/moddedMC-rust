package dev.moddedmc.companion.rig;

import org.joml.Matrix4f;
import org.joml.Vector3f;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

final class RigSkinning {
    // Positions use vertex indices. Normals use corner indices for sharp folds.
    // Treat all returned arrays as read-only, including cached quad indices.
    record Surface(RigMembrane.Plane plane, float[] xyz, float[] normals, int[] quads) {}

    private record Mesh(int[] quads, int[] vertices, int[] shade, int side) {}
    private record Layout(List<Mesh> meshes, int shadeCount) {}

    private final RigMembrane def;
    private final List<Layout> layouts;

    RigSkinning(RigMembrane def) {
        this.def = def;
        this.layouts = def.wings().stream().map(RigSkinning::compile).toList();
    }

    List<Surface> prepare(Map<String, Matrix4f> current) {
        var result = new ArrayList<Surface>();
        var point = new Vector3f();
        var sum = new Vector3f();
        var first = new Vector3f();
        var second = new Vector3f();

        for (int wIndex = 0; wIndex < def.wings().size(); wIndex++) {
            var wing = def.wings().get(wIndex);
            var skin = new Matrix4f[wing.bones().size()];
            for (int i = 0; i < skin.length; i++) {
                var pose = current.get(wing.bones().get(i));
                if (pose == null || !pose.isFinite()) return List.of();
                skin[i] = new Matrix4f(pose).mul(wing.inverseRest().get(i));
                if (!skin[i].isFinite()) return List.of();
            }

            var layout = layouts.get(wIndex);
            float[] totals = new float[layout.shadeCount() * 3];
            float[][] positions = new float[wing.planes().size()][];
            for (int i = 0; i < positions.length; i++) {
                var p = wing.planes().get(i);
                var mesh = layout.meshes().get(i);
                float[] xyz = positions[i] = new float[p.positions().length];
                float[] points = p.skinPoints() == null ? p.positions() : p.skinPoints();
                for (int v : mesh.vertices()) {
                    sum.zero();
                    for (int s = 4 * v; s < 4 * v + 4; s++) {
                        float w = p.weights()[s];
                        if (w == 0) continue;
                        int j = 3 * (p.skinPoints() == null ? v : s);
                        point.set(points[j], points[j + 1], points[j + 2]);
                        skin[p.indices()[s]].transformPosition(point);
                        sum.fma(w, point);
                    }
                    sum.mul(1f / 16);
                    if (!sum.isFinite()) return List.of();
                    put(xyz, 3 * v, sum);
                }

                int[] q = mesh.quads();
                int[] shade = mesh.shade();
                for (int j = 0; j < q.length; j += 4) {
                    int a = q[j], b = q[j + 1], c = q[j + 2], d = q[j + 3];
                    cross(xyz, a, b, c, first).mul(mesh.side());
                    cross(xyz, a, c, d, second).mul(mesh.side());
                    sum.set(first).add(second);
                    add(totals, shade[a], sum);
                    add(totals, shade[b], first);
                    add(totals, shade[c], sum);
                    add(totals, shade[d], second);
                }
            }

            for (int i = 0; i < positions.length; i++) {
                var mesh = layout.meshes().get(i);
                float[] xyz = positions[i];
                int[] q = mesh.quads();
                int[] drawn = q;
                float[] normals = new float[q.length * 3];
                int count = 0;
                for (int j = 0; j < q.length; j += 4) {
                    int a = q[j], b = q[j + 1], c = q[j + 2], d = q[j + 3];
                    cross(xyz, a, b, c, first);
                    cross(xyz, a, c, d, second);
                    first.add(second);
                    float length = first.length();
                    if (!Float.isFinite(length) || length < 1e-9f) continue;
                    first.div(length);
                    if (count != j) {
                        if (drawn == q) drawn = q.clone();
                        System.arraycopy(q, j, drawn, count, 4);
                    }
                    for (int k = 0; k < 4; k++) {
                        int s = mesh.shade()[q[j + k]];
                        sum.set(totals[s], totals[s + 1], totals[s + 2]).mul(mesh.side());
                        float size = sum.length();
                        if (Float.isFinite(size) && sum.dot(first) > 0.2f * size) {
                            sum.div(size);
                        } else {
                            sum.set(first);
                        }
                        put(normals, 3 * (count + k), sum);
                    }
                    count += 4;
                }
                if (count != q.length) {
                    drawn = Arrays.copyOf(drawn, count);
                    normals = Arrays.copyOf(normals, count * 3);
                }
                result.add(new Surface(wing.planes().get(i), xyz, normals, drawn));
            }
        }
        return List.copyOf(result);
    }

    private static void put(float[] out, int i, Vector3f v) {
        out[i] = v.x;
        out[i + 1] = v.y;
        out[i + 2] = v.z;
    }

    private static void add(float[] out, int i, Vector3f v) {
        out[i] += v.x;
        out[i + 1] += v.y;
        out[i + 2] += v.z;
    }

    private static Vector3f cross(float[] p, int a, int b, int c, Vector3f out) {
        a *= 3;
        b *= 3;
        c *= 3;
        float x = p[b] - p[a], y = p[b + 1] - p[a + 1], z = p[b + 2] - p[a + 2];
        float u = p[c] - p[a], v = p[c + 1] - p[a + 1], w = p[c + 2] - p[a + 2];
        return out.set(y * w - z * v, z * u - x * w, x * v - y * u);
    }

    private static Layout compile(RigMembrane.Wing wing) {
        var meshes = new ArrayList<Mesh>();
        var seams = new Grid(1f);
        var scratch = new Vector3f();
        Vector3f reference = null;
        int groups = 0, order = 0;
        for (var p : wing.planes()) {
            int[] q = pair(p.triangles());
            int[] vertices = Arrays.stream(q).distinct().sorted().toArray();
            var facing = new Vector3f();
            for (int j = 0; j < q.length; j += 4) {
                facing.add(cross(p.positions(), q[j], q[j + 1], q[j + 2], scratch));
                facing.add(cross(p.positions(), q[j], q[j + 2], q[j + 3], scratch));
            }
            if (reference == null) reference = facing;
            int[] shade = new int[p.positions().length / 3];
            var local = new Grid(0.01f);
            for (int v = 0; v < shade.length; v++) local.add(new Site(p, v, v, 0));
            var pending = new ArrayList<Site>();
            for (int v : vertices) {
                boolean doubled = local.find(p, v, true) != null;
                Site shared = doubled ? null : seams.find(p, v, false);
                shade[v] = shared == null ? 3 * groups++ : shared.shade();
                if (!doubled) pending.add(new Site(p, v, order++, shade[v]));
            }
            pending.forEach(seams::add);
            meshes.add(new Mesh(q, vertices, shade, reference.dot(facing) < 0 ? -1 : 1));
        }
        return new Layout(List.copyOf(meshes), groups);
    }

    private record Cell(int x, int y, int z) {}
    private record Site(RigMembrane.Plane plane, int vertex, int order, int shade) {}

    // Built only when topology changes. Preserve plane/vertex order for seam ties.
    private static final class Grid {
        final float size;
        final Map<Cell, List<Site>> cells = new HashMap<>();

        Grid(float size) {
            this.size = size;
        }

        Cell cell(float[] p, int i) {
            return new Cell((int) Math.floor(p[i] / size),
                    (int) Math.floor(p[i + 1] / size), (int) Math.floor(p[i + 2] / size));
        }

        void add(Site s) {
            cells.computeIfAbsent(cell(s.plane().positions(), s.vertex() * 3),
                    ignored -> new ArrayList<>()).add(s);
        }

        Site find(RigMembrane.Plane p, int v, boolean local) {
            int i = 3 * v;
            float[] a = p.positions();
            Cell c = cell(a, i);
            Site best = null;
            for (int x = -1; x <= 1; x++) {
                for (int y = -1; y <= 1; y++) {
                    for (int z = -1; z <= 1; z++) {
                        var bucket = cells.get(new Cell(c.x() + x, c.y() + y, c.z() + z));
                        if (bucket == null) continue;
                        for (var s : bucket) {
                            if (best != null && s.order() >= best.order()) break;
                            if (local && s.vertex() == v) continue;
                            float[] b = s.plane().positions();
                            int j = 3 * s.vertex();
                            float dx = a[i] - b[j], dy = a[i + 1] - b[j + 1];
                            float dz = a[i + 2] - b[j + 2];
                            if (dx * dx + dy * dy + dz * dz >= size * size) continue;
                            if (local) return s;
                            if (samePull(p, v, s.plane(), s.vertex())) {
                                best = s;
                                break;
                            }
                        }
                    }
                }
            }
            return best;
        }
    }

    private static boolean samePull(RigMembrane.Plane a, int v, RigMembrane.Plane b, int u) {
        for (int i = 4 * v; i < 4 * v + 4; i++) {
            float delta = a.weights()[i];
            for (int j = 4 * u; j < 4 * u + 4; j++) {
                if (a.indices()[i] == b.indices()[j]) delta -= b.weights()[j];
            }
            if (Math.abs(delta) > 0.01f) return false;
        }
        return true;
    }

    private static int next(int i) {
        return i % 3 == 2 ? i - 2 : i + 1;
    }

    private static long edge(int a, int b) {
        return ((long) a << 32) | (b & 0xffffffffL);
    }

    private static int[] pair(int[] t) {
        int n = t.length / 3;
        var edges = new HashMap<Long, Integer>();
        for (int i = 0; i < t.length; i++) {
            edges.putIfAbsent(edge(t[i], t[next(i)]), i);
        }
        int[] mate = new int[t.length], degree = new int[n], stack = new int[2 * n];
        Arrays.fill(mate, -1);
        for (int i = 0; i < t.length; i++) {
            int a = t[i], b = t[next(i)];
            if (a == b || edges.get(edge(a, b)) != i) continue;
            Integer opposite = edges.get(edge(b, a));
            if (opposite != null && opposite / 3 != i / 3) {
                mate[i] = opposite;
                degree[i / 3]++;
            }
        }

        boolean[] used = new boolean[n];
        int top = 0, scan = 0, length = 0;
        int[] out = new int[4 * n];
        for (int i = 0; i < n; i++) if (degree[i] == 1) stack[top++] = i;
        while (true) {
            while (scan < n && (used[scan] || degree[scan] == 0)) scan++;
            if (top == 0 && scan == n) break;
            int a = top == 0 ? scan : stack[--top];
            if (used[a] || degree[a] == 0) continue;
            int best = -1;
            for (int i = 3 * a; i < 3 * a + 3; i++) {
                if (mate[i] < 0 || used[mate[i] / 3]) continue;
                if (best < 0 || degree[mate[i] / 3] < degree[mate[best] / 3]) best = i;
            }
            if (best < 0) {
                degree[a] = 0;
                continue;
            }
            int b = mate[best] / 3;
            out[length++] = t[next(best)];
            out[length++] = t[next(next(best))];
            out[length++] = t[best];
            out[length++] = t[next(next(mate[best]))];
            used[a] = used[b] = true;
            for (int j = 0; j < 2; j++) {
                int start = 3 * (j == 0 ? a : b);
                for (int i = start; i < start + 3; i++) {
                    if (mate[i] < 0) continue;
                    int adjacent = mate[i] / 3;
                    if (!used[adjacent] && --degree[adjacent] == 1) stack[top++] = adjacent;
                }
            }
        }
        for (int i = 0; i < n; i++) {
            if (used[i]) continue;
            int j = 3 * i;
            out[length++] = t[j];
            out[length++] = t[j + 1];
            out[length++] = t[j + 2];
            out[length++] = t[j + 2];
        }
        return Arrays.copyOf(out, length);
    }
}
