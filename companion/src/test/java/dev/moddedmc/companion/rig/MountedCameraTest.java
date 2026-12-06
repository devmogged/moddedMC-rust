package dev.moddedmc.companion.rig;

import net.minecraft.nbt.CompoundTag;
import org.junit.jupiter.api.Test;

import java.util.UUID;

import static org.junit.jupiter.api.Assertions.*;

class MountedCameraTest {
    private final UUID mount = UUID.fromString("12345678-abcd-ef00-0000-000012345678");
    private final CompoundTag data = new CompoundTag();
    private final CompoundTag camera = new CompoundTag();

    MountedCameraTest() {
        camera.putInt("version", 1);
        camera.putString("mount_uuid", "12345678abcdef000000000012345678");
        camera.putInt("driver", 17);
        camera.putFloat("min_zoom", 5);
        camera.putFloat("initial_zoom", 6);
        camera.putFloat("max_zoom", 20);
        data.putInt("moddedmc:rig_mount", 42);
        data.put("moddedmc:mounted_camera", camera);
    }

    @Test
    void zoomUsesTheServerProfile() {
        var profile = MountedCamera.Profile.read(data, 42, mount);
        assertNotNull(profile);
        assertEquals(17, profile.driver());
        assertEquals(5.8f, profile.scrolled(profile.initial(), 1), 0.00001f);
        assertEquals(6.2f, profile.scrolled(profile.initial(), -1), 0.00001f);
        assertEquals(5f, profile.scrolled(profile.initial(), 100));
        assertEquals(20f, profile.scrolled(profile.initial(), -100));
    }

    @Test
    void ignoresStaleMountsUnknownVersionsAndInvalidBounds() {
        assertNull(MountedCamera.Profile.read(data, 43, mount));
        assertNull(MountedCamera.Profile.read(data, 42, new UUID(0, 0)));
        camera.putInt("version", 2);
        assertNull(MountedCamera.Profile.read(data, 42, mount));
        camera.putInt("version", 1);
        camera.putFloat("initial_zoom", Float.NaN);
        assertNull(MountedCamera.Profile.read(data, 42, mount));
        camera.putFloat("initial_zoom", 21);
        assertNull(MountedCamera.Profile.read(data, 42, mount));
    }
}
