package dev.moddedmc.companion.rig;

import java.lang.ref.WeakReference;
import java.util.Map;
import java.util.WeakHashMap;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.component.DataComponents;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;

/** Client-only seat positions; no dependency on GeckoLib for the passenger hooks. */
public final class RiderSeats {
    private static final Map<Entity, Sample> SAMPLES = new WeakHashMap<>();
    private static final Map<Entity, Integer> MISSING_FIXED = new WeakHashMap<>();
    private static final Map<EntityRenderState, Quaternionf> RIDER_ROTATIONS = new WeakHashMap<>();
    private static final boolean HAS_GECKOLIB = FabricLoader.getInstance().isModLoaded("geckolib");

    private RiderSeats() {}

    record Anchor(Vec3 local, Vec3 visual, Vec3 up, Quaternionf rotation, int tick, int maxAge) {}

    private record Sample(WeakReference<Entity> mount, WeakReference<ItemDisplay> display, Anchor[] anchors,
                          int tick, float delta, boolean fixed) {}

    static synchronized void clear() {
        SAMPLES.clear();
        MISSING_FIXED.clear();
        RIDER_ROTATIONS.clear();
    }

    static Anchor anchor(Entity mount, float delta, Vec3 world, int maxAge) {
        return anchor(mount, delta, world, world, new Vec3(0, 1, 0), null, maxAge);
    }

    static Anchor anchor(Entity mount, float delta, Vec3 logical, Vec3 visual, Vec3 up,
                         Quaternionf rotation, int maxAge) {
        float yaw = mount.getYRot(delta);
        Vec3 origin = renderOrigin(mount, delta);
        return new Anchor(toLocal(logical.subtract(origin), yaw), toLocal(visual.subtract(origin), yaw),
                toLocal(up, yaw), rotation == null ? null : localRiderRotation(rotation, yaw, bodyYaw(mount, delta)),
                mount.tickCount, maxAge);
    }

    static synchronized void sample(ItemDisplay display, Entity mount, float delta, boolean fixed, Anchor[] anchors) {
        SAMPLES.put(mount, new Sample(new WeakReference<>(mount), new WeakReference<>(display), anchors,
                mount.tickCount, delta, fixed));
    }

    static boolean matches(ItemDisplay display, Entity mount) {
        var item = display.itemRenderState();
        if (item == null) return false;
        var data = item.itemStack().get(DataComponents.CUSTOM_DATA);
        return data != null && data.copyTag().getIntOr("moddedmc:rig_mount", -1) == mount.getId();
    }

    public static synchronized void prepare(Entity mount, Entity rider, float delta) {
        if (!HAS_GECKOLIB || mount == null || rider.getVehicle() != mount) return;
        var sample = SAMPLES.get(mount);
        var previous = sample == null || sample.mount().get() != mount ? null : sample.display().get();
        if (previous != null && !previous.isRemoved() && matches(previous, mount)
                && sample.fixed() && sample.tick() == mount.tickCount && sample.delta() == delta) return;
        var missed = MISSING_FIXED.get(mount);
        if (missed != null && missed == mount.tickCount) return;
        if (DisplayRigs.prepareRiderSeats(mount, previous, delta)) {
            MISSING_FIXED.remove(mount);
        } else {
            MISSING_FIXED.put(mount, mount.tickCount);
        }
    }

    /** Reapply the most recent logical locator to the mount's current position and yaw. */
    public static synchronized Vec3 position(Entity mount, Entity rider, float delta) {
        var anchor = findAnchor(mount, rider);
        return anchor == null ? null : position(mount, delta, anchor.local());
    }

    public static synchronized Vec3 eyePosition(Entity mount, Entity rider, float delta) {
        var anchor = findAnchor(mount, rider);
        if (anchor == null) return null;
        var rig = cameraRig(mount, rider, delta);
        if (rig != null && rig.species().equals("nulljaw")) return null;
        return position(mount, delta, anchor.visual().add(anchor.up().scale(rider.getEyeHeight())));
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
        String cameraClip = tag.getStringOr("moddedmc:rig_clip", "");
        if (path.equals("sylvestria_display")) {
            cameraClip = tag.getCompound("moddedmc:rig_clips")
                    .map(layers -> layers.getStringOr("flight", ""))
                    .orElse("");
        }
        return new CameraRig(path.substring(0, path.length() - "_display".length()),
                cameraClip, bank, up,
                Math.clamp(tag.getIntOr("moddedmc:rig_dive_hold", 0), 0, 60),
                tag.getBooleanOr("moddedmc:rig_beaming", false));
    }

    public static synchronized Vec3 renderPosition(Entity rider, EntityRenderState state, float delta) {
        RIDER_ROTATIONS.remove(state);
        Entity mount = rider.getVehicle();
        prepare(mount, rider, delta);
        var anchor = findAnchor(mount, rider);
        if (anchor == null) return null;

        float yaw = mount.getYRot(delta);
        if (anchor.rotation() != null) {
            RIDER_ROTATIONS.put(state, worldRiderRotation(anchor.rotation(), yaw, bodyYaw(mount, delta)));
        } else {
            Vec3 up = toWorld(anchor.up(), yaw).normalize();
            if (up.lengthSqr() >= .9) {
                RIDER_ROTATIONS.put(state, new Quaternionf().rotationTo(0, 1, 0,
                        (float) up.x, (float) up.y, (float) up.z));
            }
        }
        return position(mount, delta, anchor.visual());
    }

    public static synchronized Quaternionf riderRotation(EntityRenderState state) {
        return RIDER_ROTATIONS.get(state);
    }

    private static Anchor findAnchor(Entity mount, Entity rider) {
        if (mount == null || rider.getVehicle() != mount) return null;
        var sample = SAMPLES.get(mount);
        if (sample == null || sample.mount().get() != mount) return null;
        var display = sample.display().get();
        if (display == null || display.isRemoved() || display.level() != mount.level()
                || !matches(display, mount)) return null;
        int index = mount.getPassengers().indexOf(rider);
        if (index < 0 || index >= sample.anchors().length) return null;
        var anchor = sample.anchors()[index];
        return anchor != null && fresh(anchor.tick(), mount.tickCount, anchor.maxAge()) ? anchor : null;
    }

    private static Vec3 position(Entity mount, float delta, Vec3 local) {
        return renderOrigin(mount, delta).add(toWorld(local, mount.getYRot(delta)));
    }

    // Saints Dragons 0.9.88 DragonRiderAttachments.java:135-139 matches LevelRenderer.
    static Vec3 renderOrigin(Entity entity, float delta) {
        return renderOrigin(entity.xOld, entity.yOld, entity.zOld, entity.position(), delta);
    }

    static Vec3 renderOrigin(double xOld, double yOld, double zOld, Vec3 current, float delta) {
        return new Vec3(Mth.lerp(delta, xOld, current.x), Mth.lerp(delta, yOld, current.y),
                Mth.lerp(delta, zOld, current.z));
    }

    static Quaternionf rotateWithYaw(Quaternionf rotation, float yaw) {
        return new Quaternionf().rotationY((float) Math.toRadians(-yaw)).mul(rotation);
    }

    static float bodyYaw(Entity mount, float delta) {
        return mount instanceof LivingEntity living
                ? Mth.rotLerp(delta, living.yBodyRotO, living.yBodyRot)
                : mount.getYRot(delta);
    }

    // DragonRiderAttachments.java:111-115 applies body yaw on the right of the
    // normalized bone transform. Remove it separately from the world yaw so
    // both can be updated when an animated seat sample is reused.
    static Quaternionf localRiderRotation(Quaternionf rotation, float yaw, float bodyYaw) {
        return rotateWithYaw(rotation, -yaw).rotateY((float) Math.toRadians(-bodyYaw));
    }

    static Quaternionf worldRiderRotation(Quaternionf rotation, float yaw, float bodyYaw) {
        return rotateWithYaw(rotation, yaw).rotateY((float) Math.toRadians(bodyYaw));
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
