package dev.moddedmc.companion.rig;

import dev.moddedmc.companion.Companion;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.client.CameraType;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;

/** Client-only Small Ships camera. The server publishes the actual helm, not passenger order. */
public final class ShipCamera {
    private static Entity mount;
    private static ItemDisplay hull;
    private static boolean driving;
    private static CameraType previous;
    private static float zoom = 6;

    private ShipCamera() {}

    public static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(ShipCamera::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> clear(client));
    }

    private static boolean valid(Entity vehicle, ItemDisplay display) {
        if (vehicle == null || display == null || display.isRemoved() || display.level() != vehicle.level()
                || display.itemRenderState() == null) return false;
        var stack = display.itemRenderState().itemStack();
        var model = stack.get(DataComponents.ITEM_MODEL);
        var data = stack.get(DataComponents.CUSTOM_DATA);
        if (model == null || !model.getNamespace().equals("smallships")
                || !model.getPath().matches("rig_(cog|brigg|galley|dhow|drakkar|caravel|galleon)_hull")
                || data == null) return false;
        var tag = data.copyTag();
        return tag.getIntOr("moddedmc:rig_mount", -1) == vehicle.getId()
                && tag.getStringOr("smallships:mount_uuid", "").equals(vehicle.getUUID().toString().replace("-", ""));
    }

    private static void tick(Minecraft client) {
        var rider = client.player;
        var vehicle = rider == null ? null : rider.getVehicle();
        if (!Companion.negotiated() || vehicle == null || client.level == null) {
            clear(client);
            return;
        }
        if (mount != vehicle || !valid(vehicle, hull)) {
            mount = vehicle;
            hull = null;
            for (Entity entity : client.level.entitiesForRendering()) {
                if (entity instanceof ItemDisplay display && valid(vehicle, display)) {
                    hull = display;
                    break;
                }
            }
        }
        boolean atHelm = hull != null && hull.itemRenderState().itemStack()
                .get(DataComponents.CUSTOM_DATA).copyTag().getIntOr("smallships:helm", -1) == rider.getId();
        if (atHelm && !driving && client.options.getCameraType().isFirstPerson()) {
            previous = client.options.getCameraType();
            client.options.setCameraType(CameraType.THIRD_PERSON_BACK);
        } else if (!atHelm && driving) restore(client);
        driving = atHelm;
    }

    private static void restore(Minecraft client) {
        if (previous != null && client.options.getCameraType() == CameraType.THIRD_PERSON_BACK)
            client.options.setCameraType(previous);
        previous = null;
    }

    private static void clear(Minecraft client) {
        restore(client);
        mount = null;
        hull = null;
        driving = false;
    }

    private static boolean mounted(Entity rider) {
        return rider != null && Companion.negotiated() && rider.getVehicle() == mount && valid(mount, hull);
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
        zoom = nextZoom(zoom, delta);
        return true;
    }

    static float nextZoom(float current, double wheel) {
        return (float)Math.clamp(current - wheel * .2, 5, 20);
    }
}
