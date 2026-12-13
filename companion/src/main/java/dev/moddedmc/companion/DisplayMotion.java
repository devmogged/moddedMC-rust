package dev.moddedmc.companion;

import com.mojang.math.Transformation;
import java.util.WeakHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.entity.state.DisplayEntityRenderState;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Display;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** Viewer-local yaw and vertical motion in the display's interpolated coordinate frame. */
public final class DisplayMotion {
    private DisplayMotion() {}

    // Accessories share the head's turn, even when equipped halfway through it.
    private static final WeakHashMap<Display.ItemDisplay, Turn> turns = new WeakHashMap<>();

    static final class Turn {
        private int tick;
        private float previous;
        private float current;

        Turn(int tick, float initial) {
            this.tick = tick - 1;
            previous = current = initial;
        }

        float sample(int now, float partial, float target, float rate, float limit) {
            // Rendering can skip ticks while the display is off screen.
            for (int steps = Math.clamp(now - tick, 0, 80); steps > 0; steps--) {
                previous = current;
                current += Math.clamp(Mth.wrapDegrees(target - current) * rate, -limit, limit);
            }
            tick = now;
            return previous + partial * (current - previous);
        }
    }

    static float target(Vector3f direction) {
        return (float) -Math.toDegrees(Math.atan2(direction.z, direction.x)) - 90;
    }

    private static Vector3f local(Quaternionf rotation, Vec3 direction) {
        return rotation.transformInverse(new Vector3f((float) direction.x, (float) direction.y, (float) direction.z));
    }

    public static void apply(Display.ItemDisplay display, DisplayEntityRenderState state, float partial, CompoundTag motion) {
        var previous = state.renderState;
        if (previous == null) return;
        var pose = previous.transformation().get(state.interpolationProgress);
        var rotation = new Quaternionf(pose.leftRotation());
        var parent = display.level().getEntity(motion.getIntOr("parent", -1));
        var anchor = parent instanceof Display.ItemDisplay item ? item : display;
        var client = Minecraft.getInstance();
        var viewer = motion.getBooleanOr("camera", false) ? client.getCameraEntity() : client.player;
        float initial = motion.getFloatOr("yaw", 0);
        float offset = motion.getFloatOr("offset", 0);
        float rate = motion.getFloatOr("rate", 1);
        float limit = motion.getFloatOr("limit", 180);
        float bob = motion.getFloatOr("bob", 0);
        float phase = motion.getFloatOr("phase", 0);
        if (!(Math.abs(initial) <= 360 && Math.abs(offset) <= 360 && rate >= 0 && rate <= 1
                && limit >= 0 && limit <= 180 && Math.abs(bob) <= 1 && Math.abs(phase) <= 360)) return;
        float target = initial;
        if (motion.getBooleanOr("follow", false)) {
            target = viewer == null || viewer.isInvisible() ? 0
                    : target(local(rotation, viewer.position().subtract(anchor.getPosition(partial))));
            int axis = motion.getIntOr("travel_axis", -1);
            if (axis == 0 || axis == 2) {
                var velocity = local(rotation, anchor.position().subtract(anchor.oldPosition()));
                if (velocity.lengthSquared() > 1e-10f) {
                    target = (float) -Math.toDegrees(Math.atan2(velocity.x, velocity.z)) + (axis == 0 ? 180 : 0);
                    limit = 180;
                }
            }
        }
        int tick = anchor.tickCount;
        Turn turn = turns.get(anchor);
        if (turn == null) {
            turn = new Turn(tick, motion.getBooleanOr("start_at_target", false) ? target : initial);
            turns.put(anchor, turn);
        }
        float yaw = turn.sample(tick, partial, target, rate, limit) + offset;
        var translation = new Vector3f(pose.translation());
        if (bob != 0) {
            float height = (float) Math.sin((display.level().getGameTime() + (double) partial) / 16.0 + phase) * bob;
            translation.add(rotation.transform(new Vector3f(0, height, 0)));
        }
        rotation.rotateY((float) Math.toRadians(yaw));
        if (motion.getBooleanOr("corner_origin", false)) {
            translation.sub(rotation.transform(new Vector3f(pose.scale()).mul(0.5f)));
        }
        var result = new Transformation(translation, rotation, pose.scale(), pose.rightRotation());
        state.renderState = new Display.RenderState(ignored -> result,
                previous.billboardConstraints(), previous.brightnessOverride(), previous.shadowRadius(),
                previous.shadowStrength(), previous.glowColorOverride());
    }
}
