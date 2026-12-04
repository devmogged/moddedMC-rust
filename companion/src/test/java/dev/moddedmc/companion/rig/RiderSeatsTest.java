package dev.moddedmc.companion.rig;

import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import org.joml.Quaternionf;
import org.joml.Vector3f;

import static org.junit.jupiter.api.Assertions.*;

class RiderSeatsTest {
    @Test
    void beamCameraUsesSyncedStateEvenWhenAnimationDiffers() {
        assertTrue(DragonCamera.beaming(new RiderSeats.CameraRig("raevyx", "animation.raevyx.hurt", 0, null, 0, true)));
        assertFalse(DragonCamera.beaming(new RiderSeats.CameraRig("raevyx", "animation.raevyx.lightning_beaming", 0, null, 0, false)));
        assertFalse(DragonCamera.beaming(new RiderSeats.CameraRig("cindervane", "", 0, null, 0, true)));
        assertFalse(DragonCamera.beaming(null));
    }
    @Test
    void sampledOffsetFollowsNewMountYawWithoutChangingHeight() {
        Vec3 local = RiderSeats.toLocal(new Vec3(2, 3, 0), 90);
        assertEquals(0, local.x, 1e-6);
        assertEquals(3, local.y, 1e-6);
        assertEquals(-2, local.z, 1e-6);
        Vec3 turned = RiderSeats.toWorld(local, 180);
        assertEquals(0, turned.x, 1e-6);
        assertEquals(3, turned.y, 1e-6);
        assertEquals(2, turned.z, 1e-6);
    }

    @Test
    void cachedSeatUsesTheRenderHistoryWhenReprojectedBetweenFrames() {
        // DragonRiderAttachments.java:135-139 uses xOld/yOld/zOld, matching LevelRenderer.
        Vec3 current = new Vec3(14, 8, 4);
        Vec3 sampledOrigin = RiderSeats.renderOrigin(10, 4, 0, current, .25f);
        Vec3 sampledSeat = new Vec3(12, 7, 4);
        Vec3 local = RiderSeats.toLocal(sampledSeat.subtract(sampledOrigin), 0);
        Vec3 nextOrigin = RiderSeats.renderOrigin(10, 4, 0, current, .75f);
        Vec3 seat = nextOrigin.add(RiderSeats.toWorld(local, 0));
        assertEquals(new Vec3(14, 9, 6), seat);
        assertEquals(current, RiderSeats.renderOrigin(10, 4, 0, current, 1f));
    }

    @Test
    void animatedYawSurvivesReprojectionToTheMount() {
        var boneYaw = new Quaternionf().rotationY((float) Math.toRadians(30));
        var local = RiderSeats.rotateWithYaw(boneYaw, -90);
        var facing = RiderSeats.rotateWithYaw(local, 180).transform(new Vector3f(0, 0, 1));
        assertEquals(-Math.sqrt(3) / 2, facing.x, 1e-6);
        assertEquals(0, facing.y, 1e-6);
        assertEquals(.5, facing.z, 1e-6);
    }

    @Test
    void cachedRiderRotationUpdatesBodyYawAfterAnimatedPitch() {
        // DragonRiderAttachments.java:111-115: bone rotation precedes body yaw.
        var bone = new Quaternionf().rotationX((float) Math.PI / 2);
        var sampled = new Quaternionf(bone).rotateY((float) Math.PI / 6);
        var local = RiderSeats.localRiderRotation(sampled, 0, 30);
        var facing = RiderSeats.worldRiderRotation(local, 0, 90).transform(new Vector3f(0, 0, 1));
        assertEquals(1, facing.x, 1e-6);
        assertEquals(0, facing.y, 1e-6);
        assertEquals(0, facing.z, 1e-6);

        var turned = RiderSeats.worldRiderRotation(local, 90, 90).transform(new Vector3f(0, 0, 1));
        assertEquals(0, turned.x, 1e-6);
        assertEquals(0, turned.y, 1e-6);
        assertEquals(1, turned.z, 1e-6);
    }

    @Test
    void groundLocatorsExpireAfterTwoTicks() {
        assertTrue(RiderSeats.fresh(10, 10, 2));
        assertTrue(RiderSeats.fresh(10, 12, 2));
        assertFalse(RiderSeats.fresh(10, 13, 2));
        assertFalse(RiderSeats.fresh(10, 9, 2));
        assertTrue(RiderSeats.fresh(10, 100, Integer.MAX_VALUE));
    }
}
