package dev.moddedmc.companion.rig;

import java.lang.ref.WeakReference;
import java.util.Map;
import java.util.WeakHashMap;
import net.minecraft.core.component.DataComponents;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;

/** Render-local animated locators, available even for dragons with no rider. */
final class RigLocators {
    private static final Map<Entity, Sample> SAMPLES = new WeakHashMap<>();
    private record Sample(WeakReference<Entity> mount, WeakReference<ItemDisplay> display,
                          String bone, RiderSeats.Anchor anchor) {}

    private RigLocators() {}

    static synchronized void clear() {
        SAMPLES.clear();
    }

    static synchronized void sample(ItemDisplay display, Entity mount, String bone, float delta, Vec3 world) {
        SAMPLES.put(mount, new Sample(new WeakReference<>(mount), new WeakReference<>(display),
                bone, RiderSeats.anchor(mount, delta, world, 2)));
    }

    static synchronized Vec3 position(Entity mount, String bone, float delta) {
        if (mount == null || mount.isRemoved()) return null;
        var sample = SAMPLES.get(mount);
        if (sample == null || sample.mount().get() != mount || !sample.bone().equals(bone)) return null;
        var display = sample.display().get();
        if (display == null || display.isRemoved() || display.level() != mount.level()) return null;
        var item = display.itemRenderState();
        if (item == null) return null;
        var data = item.itemStack().get(DataComponents.CUSTOM_DATA);
        if (data == null || data.copyTag().getIntOr("moddedmc:rig_mount", -1) != mount.getId()) return null;
        var anchor = sample.anchor();
        if (!RiderSeats.fresh(anchor.tick(), mount.tickCount, anchor.maxAge())) return null;
        return RiderSeats.renderOrigin(mount, delta).add(RiderSeats.toWorld(anchor.local(),
                Mth.rotLerp(delta, mount.yRotO, mount.getYRot())));
    }
}
