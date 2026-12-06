package dev.moddedmc.companion.rig;

import dev.moddedmc.companion.Companion;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.client.CameraType;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;

import java.util.UUID;

/** A third-person camera profile published on a tracked mount display. */
public final class MountedCamera {
    private static Entity mount;
    private static ItemDisplay anchor;
    private static Profile active;
    private static boolean driving;
    private static CameraType previous;
    private static float zoom;

    private MountedCamera() {}

    record Profile(int driver, float minimum, float initial, float maximum) {
        static Profile read(CompoundTag data, int mount, UUID uuid) {
            if (data.getIntOr("moddedmc:rig_mount", -1) != mount) return null;
            var tag = data.getCompound("moddedmc:mounted_camera").orElse(null);
            if (tag == null || tag.getIntOr("version", 0) != 1
                    || !tag.getStringOr("mount_uuid", "").equals(uuid.toString().replace("-", ""))) return null;
            int driver = tag.getIntOr("driver", -1);
            float minimum = tag.getFloatOr("min_zoom", Float.NaN);
            float initial = tag.getFloatOr("initial_zoom", Float.NaN);
            float maximum = tag.getFloatOr("max_zoom", Float.NaN);
            if (!(minimum >= 1 && minimum <= initial && initial <= maximum && maximum <= 32)) return null;
            return new Profile(driver, minimum, initial, maximum);
        }

        float scrolled(float current, double wheel) {
            return (float) Math.clamp(current - wheel * .2, minimum, maximum);
        }
    }

    public static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(MountedCamera::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> clear(client));
    }

    private static Profile read(Entity vehicle, ItemDisplay display) {
        if (display == null || display.isRemoved() || display.level() != vehicle.level()
                || display.itemRenderState() == null) return null;
        var data = display.itemRenderState().itemStack().get(DataComponents.CUSTOM_DATA);
        return data == null ? null : Profile.read(data.copyTag(), vehicle.getId(), vehicle.getUUID());
    }

    private static void tick(Minecraft client) {
        var rider = client.player;
        var vehicle = rider == null ? null : rider.getVehicle();
        if (!Companion.negotiated() || vehicle == null || client.level == null) {
            clear(client);
            return;
        }
        if (mount != vehicle) {
            clear(client);
            mount = vehicle;
        }
        var profile = read(vehicle, anchor);
        if (profile == null) {
            anchor = null;
            for (Entity entity : client.level.entitiesForRendering()) {
                if (entity instanceof ItemDisplay display && (profile = read(vehicle, display)) != null) {
                    anchor = display;
                    break;
                }
            }
        }
        if (profile != null) {
            zoom = active == null ? profile.initial : Math.clamp(zoom, profile.minimum, profile.maximum);
        }
        active = profile;
        boolean atControls = profile != null && profile.driver == rider.getId();
        if (atControls && !driving && client.options.getCameraType().isFirstPerson()) {
            previous = client.options.getCameraType();
            client.options.setCameraType(CameraType.THIRD_PERSON_BACK);
        } else if (!atControls && driving) restore(client);
        driving = atControls;
    }

    private static void restore(Minecraft client) {
        if (previous != null && client.options.getCameraType() == CameraType.THIRD_PERSON_BACK)
            client.options.setCameraType(previous);
        previous = null;
    }

    private static void clear(Minecraft client) {
        restore(client);
        mount = null;
        anchor = null;
        active = null;
        driving = false;
    }

    private static boolean mounted(Entity rider) {
        return active != null && anchor != null && !anchor.isRemoved() && rider != null
                && Companion.negotiated() && rider.getVehicle() == mount && rider.level() == anchor.level();
    }

    public static Vec3 pivot(Entity rider, Vec3 vanilla, float partial, boolean detached) {
        if (!detached || !mounted(rider)) return vanilla;
        var center = mount.getPosition(partial);
        return new Vec3(center.x, vanilla.y, center.z);
    }

    public static float distance(Entity rider, float vanilla, boolean detached) {
        return detached && mounted(rider) ? vanilla * Math.max(.25f, zoom - 4) : vanilla;
    }

    public static boolean scroll(double delta) {
        var client = Minecraft.getInstance();
        if (!Double.isFinite(delta) || delta == 0 || client.gui.screen() != null
                || client.options.getCameraType().isFirstPerson() || !mounted(client.player)) return false;
        zoom = active.scrolled(zoom, delta);
        return true;
    }
}
