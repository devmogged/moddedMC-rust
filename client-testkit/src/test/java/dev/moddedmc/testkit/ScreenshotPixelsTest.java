package dev.moddedmc.testkit;

import java.awt.image.BufferedImage;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ScreenshotPixelsTest {
    @Test void countIsExactAndConfinedToTheRegion() {
        var image = new BufferedImage(4, 3, BufferedImage.TYPE_INT_ARGB);
        image.setRGB(1, 1, 0xffcbdbfc);
        image.setRGB(2, 1, 0x80cbdbfc);
        image.setRGB(1, 2, 0xffcbdbfb);
        image.setRGB(0, 1, 0xffcbdbfc);
        assertEquals(2, ScreenshotPixels.count(image, 1, 1, 2, 2, 0xcbdbfc));
        assertEquals(0, ScreenshotPixels.count(image, 2, 2, 2, 1, 0xcbdbfc));
        assertEquals(3, ScreenshotPixels.count(image, 0, 0, 4, 3, 0xcbdbfc));
    }

    @Test void rejectInvalidRegionsAndColors() {
        var image = new BufferedImage(4, 3, BufferedImage.TYPE_INT_RGB);
        assertThrows(IllegalArgumentException.class, () -> ScreenshotPixels.count(image, -1, 0, 1, 1, 0));
        assertThrows(IllegalArgumentException.class, () -> ScreenshotPixels.count(image, 0, 0, 0, 1, 0));
        assertThrows(IllegalArgumentException.class, () -> ScreenshotPixels.count(image, 3, 2, 2, 1, 0));
        assertThrows(IllegalArgumentException.class, () -> ScreenshotPixels.count(image, 0, 0, 1, 1, 0x1000000));
    }
}
