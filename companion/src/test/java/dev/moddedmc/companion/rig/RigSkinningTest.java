package dev.moddedmc.companion.rig;

import org.joml.Matrix4f;
import org.junit.jupiter.api.Test;

import java.util.Arrays;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

class RigSkinningTest {
    private static final float EPS = 1e-5f;

    private static RigMembrane.Plane plane(float[] xyz, int... triangles) {
        int n = xyz.length / 3;
        int[] indices = new int[4 * n];
        Arrays.fill(indices, -1);
        float[] weights = new float[4 * n], points = new float[12 * n];
        for (int v = 0; v < n; v++) {
            indices[4 * v] = 0;
            weights[4 * v] = 1;
            System.arraycopy(xyz, 3 * v, points, 12 * v, 3);
        }
        return new RigMembrane.Plane("a", 0, xyz, new float[2 * n],
                triangles, indices, weights, points);
    }

    private static RigMembrane def(RigMembrane.Plane... planes) {
        return new RigMembrane(List.of(new RigMembrane.Wing(
                List.of("a"), List.of(new Matrix4f()), List.of(planes))));
    }

    @Test
    void blendsDistinctPointsInModelUnitsWithoutMutatingThePose() {
        var p = plane(new float[]{0,0,0, 16,0,0, 0,16,0}, 0,1,2);
        for (int v = 0; v < 3; v++) {
            p.skinPoints()[12 * v] += 2;
            System.arraycopy(p.positions(), 3 * v, p.skinPoints(), 12 * v + 3, 3);
            p.indices()[4 * v + 1] = 1;
            p.weights()[4 * v] = 0.25f;
            p.weights()[4 * v + 1] = 0.75f;
        }
        var wing = new RigMembrane.Wing(List.of("a", "b"),
                List.of(new Matrix4f().translation(-2, 0, 0), new Matrix4f()), List.of(p));
        var pose = new Matrix4f().rotationZ((float) (Math.PI / 2));
        var original = new Matrix4f(pose);
        var s = new RigSkinning(new RigMembrane(List.of(wing))).prepare(
                Map.of("a", pose, "b", new Matrix4f().translation(0, 0, 16))).getFirst();
        assertArrayEquals(new float[]{0,0,.75f, .75f,.25f,.75f, -.25f,.75f,.75f}, s.xyz(), EPS);
        assertArrayEquals(new int[]{0,1,2,2}, s.quads());
        assertEquals(original, pose);
        assertSame(p, s.plane());
    }

    @Test
    void pairsOppositeEdgesAndKeepsAnIsolatedTriangle() {
        var p = plane(new float[]{0,0,0, 16,0,0, 16,16,0, 0,16,0,
                32,0,0, 48,0,0, 32,16,0}, 0,1,2, 0,2,3, 4,5,6);
        var s = new RigSkinning(def(p)).prepare(Map.of("a", new Matrix4f())).getFirst();
        assertArrayEquals(new int[]{2,3,0,1, 4,5,6,6}, s.quads());
        assertEquals(24, s.normals().length);
        for (int i = 0; i < s.normals().length; i += 3) {
            assertArrayEquals(new float[]{0,0,1}, Arrays.copyOfRange(s.normals(), i, i + 3), EPS);
        }
    }

    @Test
    void sharesAreaWeightedSeamNormalsAcrossOppositeWindings() {
        var a = plane(new float[]{0,0,0, 16,0,0, 0,16,0}, 0,1,2);
        var b = plane(new float[]{0,0,0, 0,16,16, 16,0,0}, 0,1,2);
        var s = new RigSkinning(def(a, b)).prepare(Map.of("a", new Matrix4f()));
        float k = 1f / (float) Math.sqrt(5);
        assertArrayEquals(new float[]{0,-k,2*k}, Arrays.copyOf(s.get(0).normals(), 3), EPS);
        assertArrayEquals(new float[]{0,k,-2*k}, Arrays.copyOf(s.get(1).normals(), 3), EPS);
        assertArrayEquals(new float[]{0,0,1},
                Arrays.copyOfRange(s.get(0).normals(), 6, 9), EPS);
    }

    @Test
    void invalidOrCollapsedPoseCannotLeakPreviousGeometry() {
        var d = def(plane(new float[]{0,0,0, 16,0,0, 0,16,0}, 0,1,2));
        var first = new RigSkinning(d).prepare(Map.of("a", new Matrix4f())).getFirst();
        assertTrue(new RigSkinning(d).prepare(Map.of()).isEmpty());
        assertTrue(new RigSkinning(d).prepare(Map.of("a", new Matrix4f().m30(Float.NaN))).isEmpty());
        var flat = new RigSkinning(d).prepare(Map.of("a", new Matrix4f().scaling(0))).getFirst();
        assertEquals(0, flat.quads().length);
        assertEquals(0, flat.normals().length);
        assertArrayEquals(new int[]{0,1,2,2}, first.quads());
        assertEquals(1f, first.xyz()[3], EPS);
    }
}
