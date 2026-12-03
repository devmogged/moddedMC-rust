package dev.moddedmc.companion;

import java.util.Random;

/** Double-precision simplex sampler for position tint declarations using legacy octave seeding. */
final class LegacyTintNoise {
    private static final double F2 = (Math.sqrt(3) - 1) / 2;
    private static final double G2 = (3 - Math.sqrt(3)) / 6;
    private static final float[] SINE = new float[65536];
    static {
        for (int i = 0; i < SINE.length; i++) SINE[i] = (float) Math.sin(i * Math.PI * 2 / SINE.length);
    }

    private final int[] permutation = new int[256];
    private final double offsetX, offsetY, offsetZ;

    LegacyTintNoise(Random random) {
        offsetX = random.nextDouble() * 256;
        offsetY = random.nextDouble() * 256;
        offsetZ = random.nextDouble() * 256;
        for (int i = 0; i < 256; i++) permutation[i] = i;
        for (int i = 0; i < 256; i++) {
            int j = i + random.nextInt(256 - i);
            int a = permutation[i];
            permutation[i] = permutation[j];
            permutation[j] = a;
        }
    }

    static float sin(float angle) { return SINE[(int) (angle * 10430.378f) & 65535]; }
    static float cos(float angle) { return SINE[(int) (angle * 10430.378f + 16384f) & 65535]; }

    private int perm(int i) { return permutation[i & 255]; }

    private static int floor(double n) {
        int i = (int) n;
        return n < i ? i - 1 : i;
    }

    private static double corner(int gradient, double x, double y, double z, double radius) {
        double weight = radius - x*x - y*y - z*z;
        if (weight < 0) return 0;
        // Twelve edge directions of a cube, ordered by the missing axis and two signs.
        int signs = gradient & 3;
        double first = (signs & 1) == 0 ? 1 : -1;
        double second = (signs & 2) == 0 ? 1 : -1;
        double dot = switch (gradient / 4) {
            case 0 -> first*x + second*y;
            case 1 -> first*x + second*z;
            default -> first*y + second*z;
        };
        weight *= weight;
        return weight * weight * dot;
    }

    double sample(double x, double y) {
        double skew = (x+y)*F2;
        int i = floor(x+skew), j = floor(y+skew);
        double unskew = (i+j)*G2;
        double a = x-(i-unskew), b = y-(j-unskew);
        int di = a > b ? 1 : 0, dj = 1-di;
        double c0 = corner(perm(i+perm(j))%12, a,b,0,0.5);
        double c1 = corner(perm(i+di+perm(j+dj))%12, a-di+G2,b-dj+G2,0,0.5);
        double c2 = corner(perm(i+1+perm(j+1))%12, a-1+2*G2,b-1+2*G2,0,0.5);
        return 70*(c0+c1+c2);
    }

    double originSample() {
        double skew = (offsetX+offsetY+offsetZ)*(1.0/3);
        int i = floor(offsetX+skew), j = floor(offsetY+skew), k = floor(offsetZ+skew);
        double unskew = (i+j+k)*(1.0/6);
        double x = offsetX-(i-unskew), y = offsetY-(j-unskew), z = offsetZ-(k-unskew);
        // Rank the coordinates to locate the two intermediate tetrahedron vertices.
        int rx = (x >= y ? 1 : 0)+(x >= z ? 1 : 0);
        int ry = (y > x ? 1 : 0)+(y >= z ? 1 : 0);
        int rz = 3-rx-ry;
        double sum = 0;
        for (int n = 0; n < 4; n++) {
            int dx = rx >= 3-n ? 1 : 0, dy = ry >= 3-n ? 1 : 0, dz = rz >= 3-n ? 1 : 0;
            double step = n*(1.0/6);
            sum += corner(perm(i+dx+perm(j+dy+perm(k+dz)))%12,
                    x-dx+step, y-dy+step, z-dz+step, 0.6);
        }
        return 32*sum;
    }
}
