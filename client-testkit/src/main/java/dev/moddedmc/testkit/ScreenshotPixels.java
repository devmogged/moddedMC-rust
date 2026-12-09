package dev.moddedmc.testkit;

import java.awt.image.BufferedImage;

/** Count exact RGB values in a bounded region of an actual captured framebuffer. */
final class ScreenshotPixels {
    private ScreenshotPixels() {}

    static int count(BufferedImage image, int x, int y, int width, int height, int rgb) {
        if (x < 0 || y < 0 || width < 1 || height < 1
                || width > image.getWidth() - x || height > image.getHeight() - y
                || rgb < 0 || rgb > 0xffffff) {
            throw new IllegalArgumentException("Invalid screenshot pixel region or RGB");
        }
        int count = 0;
        for (int row = y; row < y + height; row++) {
            for (int col = x; col < x + width; col++) {
                if ((image.getRGB(col, row) & 0xffffff) == rgb) count++;
            }
        }
        return count;
    }
}
