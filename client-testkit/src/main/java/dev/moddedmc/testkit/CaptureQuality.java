package dev.moddedmc.testkit;

import java.awt.image.BufferedImage;

/** Reject uniform or nearly black framebuffers independently of HUD/text at the edges. */
final class CaptureQuality {
    private CaptureQuality() {}
    record Sample(double deviation, double brightFraction) {
        boolean blank() { return deviation < 2.0 || brightFraction < 0.01; }
    }
    static Sample sample(BufferedImage image) {
        long n = 0, bright = 0;
        double[] sum = new double[3], squares = new double[3];
        int w = image.getWidth(), h = image.getHeight();
        // The middle 80% horizontally and 70% vertically excludes chat, hotbar and toasts.
        for (int y = h * 15 / 100; y < h * 85 / 100; y += 2) {
            for (int x = w / 10; x < w * 9 / 10; x += 2) {
                int pixel = image.getRGB(x, y);
                int r = pixel >> 16 & 255, g = pixel >> 8 & 255, b = pixel & 255;
                sum[0] += r; sum[1] += g; sum[2] += b;
                squares[0] += r*r; squares[1] += g*g; squares[2] += b*b;
                if (Math.max(r, Math.max(g, b)) >= 24) bright++;
                n++;
            }
        }
        if (n == 0) return new Sample(0, 0);
        double variance = 0;
        for (int i = 0; i < 3; i++)
            variance += Math.max(0, squares[i]/n - (sum[i]/n)*(sum[i]/n));
        return new Sample(Math.sqrt(variance/3), (double)bright/n);
    }
}
