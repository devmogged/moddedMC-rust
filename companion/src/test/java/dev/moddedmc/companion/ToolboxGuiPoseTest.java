package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class ToolboxGuiPoseTest {
    @Test void releasedLinearLidAndExponentialDrawersInterpolateAndClose() {
        var pose = new ToolboxGuiPose();
        assertTrue(pose.closed());
        pose.tick(true);
        assertEquals(.1f, pose.lid(.5f), 1.0e-6f);
        assertEquals(.1f, pose.drawers(.5f), 1.0e-6f);
        pose.tick(true);
        assertEquals(.4f, pose.lid(1), 1.0e-6f);
        assertEquals(.36f, pose.drawers(1), 1.0e-6f);
        for (int i = 0; i < 3; i++) pose.tick(true);
        assertEquals(1, pose.lid(1), 1.0e-6f);
        assertEquals(.67232f, pose.drawers(1), 1.0e-6f);
        pose.tick(false);
        assertEquals(.8f, pose.lid(1), 1.0e-6f);
        assertEquals(.537856f, pose.drawers(1), 1.0e-6f);
        assertFalse(pose.closed());
        for (int i = 0; i < 80; i++) pose.tick(false);
        assertTrue(pose.closed());
    }

    @Test void reopeningUsesTheObservedPartialPoseWithoutReset() {
        var pose = new ToolboxGuiPose();
        pose.tick(true);
        pose.tick(true);
        pose.tick(false);
        assertEquals(.2f, pose.lid(1), 1.0e-6f);
        assertEquals(.288f, pose.drawers(1), 1.0e-6f);
        pose.tick(true);
        assertEquals(.3f, pose.lid(.5f), 1.0e-6f);
        assertEquals(.4304f, pose.drawers(1), 1.0e-6f);
    }
    @Test void releasedHingeAndDrawerOffsetsApplyToTheActualModelOrigin() {
        var pivot = new Vector3f(0, -6 / 16f, 12 / 16f);
        var fixed = ToolboxGuiRender.lidTransform(1).transformPosition(new Vector3f(pivot));
        assertEquals(pivot.x, fixed.x, 1.0e-6f);
        assertEquals(pivot.y, fixed.y, 1.0e-6f);
        assertEquals(pivot.z, fixed.z, 1.0e-6f);
        var first = ToolboxGuiRender.drawerTransform(1, 0).transformPosition(new Vector3f());
        var second = ToolboxGuiRender.drawerTransform(1, 1).transformPosition(new Vector3f());
        assertEquals(0, first.y, 1.0e-6f);
        assertEquals(-.35f, first.z, 1.0e-6f);
        assertEquals(-.125f, second.y, 1.0e-6f);
        assertEquals(-.175f, second.z, 1.0e-6f);
    }

}
