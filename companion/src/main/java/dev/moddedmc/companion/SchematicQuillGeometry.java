package dev.moddedmc.companion;

import java.util.ArrayList;
import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.util.Mth;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

/** Released Quill box, voxel-face trace, tiled faces and solid line cuboids. */
final class SchematicQuillGeometry {
    private static final float FACE_MARGIN = 0.45f;
    static final float INFLATE = 1 / 128f;
    static final float EDGE_WIDTH = 1 / 16f;
    private static final Direction[] FACES = {
            Direction.DOWN, Direction.UP, Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST
    };

    private SchematicQuillGeometry() {}

    static AABB selection(BlockPos first, BlockPos second) {
        return new AABB(Math.min(first.getX(), second.getX()), Math.min(first.getY(), second.getY()),
                Math.min(first.getZ(), second.getZ()), (double) Math.max(first.getX(), second.getX()) + 1,
                (double) Math.max(first.getY(), second.getY()) + 1,
                (double) Math.max(first.getZ(), second.getZ()) + 1);
    }

    static AABB interpolate(AABB before, AABB after, float partial) {
        return new AABB(Mth.lerp(partial, before.minX, after.minX), Mth.lerp(partial, before.minY, after.minY),
                Mth.lerp(partial, before.minZ, after.minZ), Mth.lerp(partial, before.maxX, after.maxX),
                Mth.lerp(partial, before.maxY, after.maxY), Mth.lerp(partial, before.maxZ, after.maxZ));
    }

    static Vec3 target(Vec3 origin, float yaw, float pitch, double range) {
        float y = -yaw * ((float) Math.PI / 180F) - (float) Math.PI;
        float x = -pitch * ((float) Math.PI / 180F);
        float horizontal = -Mth.cos(x);
        return origin.add((double) (Mth.sin(y) * horizontal) * range,
                (double) Mth.sin(x) * range, (double) (Mth.cos(y) * horizontal) * range);
    }

    private static boolean finite(Vec3 p) {
        return Double.isFinite(p.x) && Double.isFinite(p.y) && Double.isFinite(p.z);
    }

    private static Direction nearest(int x, int y, int z) {
        Direction best = Direction.NORTH;
        double max = 0;
        for (Direction face : FACES) {
            double score = (double) x * face.getStepX() + (double) y * face.getStepY()
                    + (double) z * face.getStepZ();
            if (score > max) {
                max = score;
                best = face;
            }
        }
        return best;
    }

    private static boolean changed(AABB box, boolean inside, int x, int y, int z) {
        return inside != box.contains(new Vec3(x + 0.5, y + 0.5, z + 0.5));
    }

    private static double crossing(double start, double end, int cell, int destination) {
        if (destination == cell) return 999;
        double boundary = destination > cell ? (double) cell + 1 : cell;
        double distance = (boundary - start) / (end - start);
        return distance == -0.0D ? -1.0E-4D : distance;
    }

    static Direction pointedFace(AABB raw, Vec3 eye, Vec3 target, Vec3 camera) {
        if (!finite(eye) || !finite(target) || !finite(camera)) return null;
        AABB box = raw.inflate(FACE_MARGIN);
        boolean inside = box.contains(camera);
        int x = Mth.floor(eye.x), y = Mth.floor(eye.y), z = Mth.floor(eye.z);
        int dx = Mth.floor(target.x), dy = Mth.floor(target.y), dz = Mth.floor(target.z);
        if (changed(box, inside, x, y, z)) {
            var face = nearest(dx - x, dy - y, dz - z);
            return inside ? face.getOpposite() : face;
        }
        Vec3 start = eye;
        for (int remaining = 200; remaining >= 0; remaining--) {
            if (!finite(start) || (x == dx && y == dy && z == dz)) return null;
            double tx = crossing(start.x, target.x, x, dx);
            double ty = crossing(start.y, target.y, y, dy);
            double tz = crossing(start.z, target.z, z, dz);
            double vx = target.x - start.x, vy = target.y - start.y, vz = target.z - start.z;
            Direction face;
            if (tx < ty && tx < tz) {
                face = dx > x ? Direction.WEST : Direction.EAST;
                start = new Vec3(dx > x ? (double) x + 1 : x, start.y + vy * tx, start.z + vz * tx);
            } else if (ty < tz) {
                face = dy > y ? Direction.DOWN : Direction.UP;
                start = new Vec3(start.x + vx * ty, dy > y ? (double) y + 1 : y, start.z + vz * ty);
            } else {
                face = dz > z ? Direction.NORTH : Direction.SOUTH;
                start = new Vec3(start.x + vx * tz, start.y + vy * tz, dz > z ? (double) z + 1 : z);
            }
            x = Mth.floor(start.x) - (face == Direction.EAST ? 1 : 0);
            y = Mth.floor(start.y) - (face == Direction.UP ? 1 : 0);
            z = Mth.floor(start.z) - (face == Direction.SOUTH ? 1 : 0);
            if (changed(box, inside, x, y, z)) return inside ? face.getOpposite() : face;
        }
        return null;
    }

    private static PrivateMeshes.Quad quad(float[][] points, Direction face, float u, float v) {
        float[][] uv = {{0, 0}, {0, v}, {u, v}, {u, 0}};
        var vertices = new ArrayList<PrivateMeshes.Vertex>(4);
        for (int i = 0; i < 4; i++) {
            var p = points[i];
            vertices.add(new PrivateMeshes.Vertex(p[0], p[1], p[2], uv[i][0], uv[i][1]));
        }
        return new PrivateMeshes.Quad(List.copyOf(vertices), face.getStepX(), face.getStepY(),
                face.getStepZ(), null);
    }

    static PrivateMeshes.Quad face(AABB b, Direction face, boolean tile) {
        float x = (float) b.minX, y = (float) b.minY, z = (float) b.minZ;
        float X = (float) b.maxX, Y = (float) b.maxY, Z = (float) b.maxZ;
        float width = tile ? X - x : 1, height = tile ? Y - y : 1, depth = tile ? Z - z : 1;
        return switch (face) {
            case DOWN -> quad(new float[][]{{x,y,Z},{x,y,z},{X,y,z},{X,y,Z}}, face, width, depth);
            case UP -> quad(new float[][]{{x,Y,z},{x,Y,Z},{X,Y,Z},{X,Y,z}}, face, width, depth);
            case NORTH -> quad(new float[][]{{X,Y,z},{X,y,z},{x,y,z},{x,Y,z}}, face, width, height);
            case SOUTH -> quad(new float[][]{{x,Y,Z},{x,y,Z},{X,y,Z},{X,Y,Z}}, face, width, height);
            case WEST -> quad(new float[][]{{x,Y,z},{x,y,z},{x,y,Z},{x,Y,Z}}, face, depth, height);
            case EAST -> quad(new float[][]{{X,Y,Z},{X,y,Z},{X,y,z},{X,Y,z}}, face, depth, height);
        };
    }

    static List<PrivateMeshes.Quad> faces(AABB box, Direction selected, boolean onlySelected) {
        var result = new ArrayList<PrivateMeshes.Quad>(6);
        for (Direction face : FACES) {
            if ((face == selected) == onlySelected) result.add(face(box, face, true));
        }
        return List.copyOf(result);
    }

    static List<PrivateMeshes.Quad> edges(AABB box, float width) {
        var result = new ArrayList<PrivateMeshes.Quad>(72);
        double half = width / 2;
        double[] low = {box.minX, box.minY, box.minZ}, high = {box.maxX, box.maxY, box.maxZ};
        // Each of the 12 axis-aligned lines is the release's solid cuboid:
        // half width on every side, including both end caps.
        for (int axis = 0; axis < 3; axis++) {
            int u = (axis + 1) % 3, v = (axis + 2) % 3;
            for (int i = 0; i < 2; i++) {
                for (int j = 0; j < 2; j++) {
                    double[] min = new double[3], max = new double[3];
                    min[axis] = low[axis] - half;
                    max[axis] = high[axis] + half;
                    double a = i == 0 ? low[u] : high[u];
                    double b = j == 0 ? low[v] : high[v];
                    min[u] = a - half; max[u] = a + half;
                    min[v] = b - half; max[v] = b + half;
                    var edge = new AABB(min[0], min[1], min[2], max[0], max[1], max[2]);
                    for (Direction side : FACES) result.add(face(edge, side, false));
                }
            }
        }
        return List.copyOf(result);
    }
}
