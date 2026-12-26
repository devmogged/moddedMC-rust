package dev.moddedmc.companion;

import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class MinecartCouplingGeometryTest {
    private static MinecartCouplingGeometry.Sample offRail(int id, Vec3 p, float yaw) {
        return new MinecartCouplingGeometry.Sample(id, p, p, yaw, 0, 0, null, null, null);
    }

    @Test
    void twoFittingsFaceTheGapAndOnlyConnectorLengthIsScaled() {
        var first = offRail(31, new Vec3(0.5, 1, 1.5), 180);
        var second = offRail(32, new Vec3(2.5, 1, 1.5), 180);
        var a = MinecartCouplingGeometry.part(first, second, 0);
        var b = MinecartCouplingGeometry.part(first, second, 2);
        var connector = MinecartCouplingGeometry.part(first, second, 4);
        assertEquals(1.3125, a.position().x, 0.002);
        assertEquals(1.6875, b.position().x, 0.002);
        assertEquals(1.5, a.position().y, 0.002);
        assertEquals(a.position(), connector.position());
        assertEquals(a.position().distanceTo(b.position()), connector.scale().x(), 1e-6);
        assertEquals(0.375, connector.scale().x(), 0.004);
        assertEquals(1.0f, connector.scale().y());
        assertEquals(1.0f, connector.scale().z());
        assertEquals(a.position(), MinecartCouplingGeometry.part(first, second, 1).position());
        assertEquals(b.position(), MinecartCouplingGeometry.part(first, second, 3).position());
        var localEnd = connector.rotation().transform(
                new org.joml.Vector3f(connector.scale().x(), 0, 0));
        var actualEnd = connector.position().add(localEnd.x, localEnd.y, localEnd.z);
        assertTrue(actualEnd.distanceTo(b.position()) < 1e-6);
        assertNull(MinecartCouplingGeometry.part(first, second, 5));
    }

    @Test
    void railSamplesAffectTheActualEndpointAndConnectorPitch() {
        var leftPos = new Vec3(0.5, 0.5, 1.5);
        var rightPos = new Vec3(2.5, 2.5, 1.5);
        var first = new MinecartCouplingGeometry.Sample(31, leftPos, leftPos, 0, 0, 0,
                leftPos, new Vec3(0.2, 0.2, 1.5), new Vec3(0.8, 0.8, 1.5));
        var second = new MinecartCouplingGeometry.Sample(32, rightPos, rightPos, 0, 0, 0,
                rightPos, new Vec3(2.2, 2.2, 1.5), new Vec3(2.8, 2.8, 1.5));
        var a = MinecartCouplingGeometry.part(first, second, 0);
        var b = MinecartCouplingGeometry.part(first, second, 2);
        var connector = MinecartCouplingGeometry.part(first, second, 4);
        assertNotEquals(1.0, a.position().y, 0.05);
        assertTrue(b.position().y > a.position().y);
        var end = connector.rotation().transform(new org.joml.Vector3f(connector.scale().x(), 0, 0));
        assertTrue(connector.position().add(end.x, end.y, end.z).distanceTo(b.position()) < 1e-6);
    }

    @Test
    void fixedDisplayKeepsBothActualConnectorEndsAfterItsNativeHalfTurn() {
        var part = new MinecartCouplingGeometry.Part(new Vec3(12, 5, -3),
                new org.joml.Quaternionf().rotationY(0.7f).rotateZ(0.35f),
                new org.joml.Vector3f(0.6f, 1, 1));
        var anchor = new org.joml.Vector3f(10, 4, -5);
        float yaw = 37, pitch = -22;
        var transform = MinecartCouplingPresentation.displayTransform(part,
                anchor.x(), anchor.y(), anchor.z(), yaw, pitch);
        // This matches the current stock Testkit's actual baked item-display
        // matrix, including FIXED orientation and the renderer's internal Y turn.
        var rendered = new org.joml.Matrix4f()
                .rotateYXZ((float) Math.toRadians(-yaw), (float) Math.toRadians(pitch), 0)
                .mul(transform.getMatrix()).rotateY((float) Math.PI);
        var start = new org.joml.Vector3f(-0.5f, -0.5f, -0.5f).mulPosition(rendered).add(anchor);
        var end = new org.joml.Vector3f(0.5f, -0.5f, -0.5f).mulPosition(rendered).add(anchor);
        var expectedStart = new org.joml.Vector3f(12, 5, -3);
        var expectedEnd = part.rotation().transform(new org.joml.Vector3f(part.scale().x(), 0, 0))
                .add(expectedStart);
        assertTrue(start.distance(expectedStart) < 1e-5f);
        assertTrue(end.distance(expectedEnd) < 1e-5f);
    }
}
