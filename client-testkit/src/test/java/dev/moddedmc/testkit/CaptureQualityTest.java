package dev.moddedmc.testkit;

import java.awt.image.BufferedImage;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class CaptureQualityTest {
    @Test void blackWithHudAndUniformSkyFail() {
        var image = new BufferedImage(1280, 720, BufferedImage.TYPE_INT_RGB);
        var g = image.createGraphics();
        try {
            g.setColor(java.awt.Color.WHITE);
            g.fillRect(10, 650, 300, 40);
            g.fillRect(639, 350, 3, 20);
            assertTrue(CaptureQuality.sample(image).blank());
            g.setColor(java.awt.Color.CYAN);
            g.fillRect(0,0,1280,720);
            assertTrue(CaptureQuality.sample(image).blank());
        } finally { g.dispose(); }
    }

    @Test void contrastingSceneAndDarkTexturePass() {
        var image = new BufferedImage(1280, 720, BufferedImage.TYPE_INT_RGB);
        var g = image.createGraphics();
        try {
            g.setColor(new java.awt.Color(25, 30, 32));
            g.fillRect(0,0,1280,720);
            g.setColor(new java.awt.Color(45, 50, 55));
            g.fillRect(640,0,640,720);
            assertFalse(CaptureQuality.sample(image).blank());
        } finally { g.dispose(); }
    }
}
