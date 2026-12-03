package dev.moddedmc.companion.rig;

import java.lang.ref.WeakReference;
import java.util.Map;
import java.util.WeakHashMap;
import net.minecraft.core.component.DataComponents;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;

/** Client-only seat positions; no dependency on GeckoLib for the passenger hooks. */
public final class RiderSeats {
    private static final Map<Entity, Sample> SAMPLES = new WeakHashMap<>();
    private static final Map<EntityRenderState, Quaternionf> RIDER_TILTS = new WeakHashMap<>();

    private RiderSeats() {}

    record Anchor(Vec3 local, Vec3 up, int tick, int maxAge) {}

    private record Sample(WeakReference<Entity> mount, WeakReference<ItemDisplay> display, Anchor[] anchors) {}

    static synchronized void clear() {
        SAMPLES.clear();
        RIDER_TILTS.clear();
    }

    static Anchor anchor(Entity mount, float delta, Vec3 world, int maxAge) {
        return anchor(mount, delta, world, new Vec3(0, 1, 0), maxAge);
    }

    static Anchor anchor(Entity mount, float delta, Vec3 world, Vec3 up, int maxAge) {
        float yaw = Mth.rotLerp(delta, mount.yRotO, mount.getYRot());
        return new Anchor(toLocal(world.subtract(mount.getPosition(delta)), yaw),
                toLocal(up, yaw), mount.tickCount, maxAge);
    }

    static synchronized void sample(ItemDisplay display, Entity mount, Anchor[] anchors) {
        SAMPLES.put(mount, new Sample(new WeakReference<>(mount), new WeakReference<>(display), anchors));
    }

    /** Reapply the sampled offset to the mount's current position and yaw, as Java does. */
    public static synchronized Vec3 position(Entity mount, Entity rider, float delta) {
        return position(mount, rider, delta, 0);
    }

    public static synchronized Vec3 eyePosition(Entity mount, Entity rider, float delta) {
        return position(mount, rider, delta, rider.getEyeHeight());
    }

    public record CameraRig(String species, String clip, double bank, Vec3 up, int diveHold, boolean beaming) {}

    public static synchronized CameraRig cameraRig(Entity mount, Entity rider) {
        return cameraRig(mount, rider, 1);
    }

    public static synchronized CameraRig cameraRig(Entity mount, Entity rider, float delta) {
        if (mount == null || rider.getVehicle() != mount) return null;
        var sample = SAMPLES.get(mount);
        if (sample == null || sample.mount().get() != mount) return null;
        var display = sample.display().get();
        if (display == null || display.isRemoved() || display.level() != mount.level()) return null;
        var item = display.itemRenderState();
        if (item == null) return null;
        var model = item.itemStack().get(DataComponents.ITEM_MODEL);
        var data = item.itemStack().get(DataComponents.CUSTOM_DATA);
        if (model == null || !model.getNamespace().equals("saintsdragons") || data == null) return null;
        var tag = data.copyTag();
        if (tag.getIntOr("moddedmc:rig_mount", -1) != mount.getId()) return null;
        int index = mount.getPassengers().indexOf(rider);
        var anchor = index >= 0 && index < sample.anchors().length ? sample.anchors()[index] : null;
        double bank = anchor != null && fresh(anchor.tick(), mount.tickCount, anchor.maxAge())
                ? Math.toDegrees(Math.atan2(-anchor.up().x, anchor.up().y)) : 0;
        String path = model.getPath();
        if (!path.endsWith("_display")) return null;
        if (path.equals("raevyx_display")) {
            bank = Mth.lerp(delta, tag.getFloatOr("moddedmc:rig_bank_previous", 0),
                    tag.getFloatOr("moddedmc:rig_bank", 0));
        }
        Vec3 up = anchor != null && fresh(anchor.tick(), mount.tickCount, anchor.maxAge())
                ? toWorld(anchor.up(), Mth.rotLerp(delta, mount.yRotO, mount.getYRot())) : null;
        return new CameraRig(path.substring(0, path.length() - "_display".length()),
                tag.getStringOr("moddedmc:rig_clip", ""), bank, up,
                Math.clamp(tag.getIntOr("moddedmc:rig_dive_hold", 0), 0, 60),
                tag.getBooleanOr("moddedmc:rig_beaming", false));
    }

    /** Pitch and roll follow the sampled seat, while vanilla retains the rider's yaw. */
    public static synchronized void updateRiderTilt(Entity rider, EntityRenderState state, float delta) {
        RIDER_TILTS.remove(state);
        var rig = cameraRig(rider.getVehicle(), rider, delta);
        if (rig == null || rig.up() == null) return;
        Vec3 up = rig.up().normalize();
        if (up.lengthSqr() < .9) return;
        RIDER_TILTS.put(state, new Quaternionf().rotationTo(0, 1, 0,
                (float)up.x, (float)up.y, (float)up.z));
    }

    public static synchronized Quaternionf riderTilt(EntityRenderState state) {
        return RIDER_TILTS.get(state);
    }

    private static Vec3 position(Entity mount, Entity rider, float delta, float eyeHeight) {
        if (mount == null || rider.getVehicle() != mount) return null;
        var sample = SAMPLES.get(mount);
        if (sample == null || sample.mount().get() != mount) return null;
        var display = sample.display().get();
        if (display == null || display.isRemoved() || display.level() != mount.level()) return null;
        var item = display.itemRenderState();
        if (item == null) return null;
        var data = item.itemStack().get(DataComponents.CUSTOM_DATA);
        if (data == null || data.copyTag().getIntOr("moddedmc:rig_mount", -1) != mount.getId()) return null;
        int index = mount.getPassengers().indexOf(rider);
        if (index < 0 || index >= sample.anchors().length) return null;
        var anchor = sample.anchors()[index];
        if (anchor == null || !fresh(anchor.tick(), mount.tickCount, anchor.maxAge())) return null;
        return mount.getPosition(delta).add(toWorld(anchor.local().add(anchor.up().scale(eyeHeight)),
                Mth.rotLerp(delta, mount.yRotO, mount.getYRot())));
    }

    static boolean fresh(int sampled, int now, int maxAge) {
        return now >= sampled && (long) now - sampled <= maxAge;
    }

    static Vec3 toLocal(Vec3 offset, float yaw) {
        return toWorld(offset, -yaw);
    }

    static Vec3 toWorld(Vec3 offset, float yaw) {
        double angle = Math.toRadians(yaw);
        double sin = Math.sin(angle), cos = Math.cos(angle);
        return new Vec3(offset.x * cos - offset.z * sin, offset.y, offset.x * sin + offset.z * cos);
    }
}
