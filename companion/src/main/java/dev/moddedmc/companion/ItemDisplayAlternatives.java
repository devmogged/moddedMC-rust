package dev.moddedmc.companion;

import com.mojang.math.Transformation;
import net.minecraft.client.renderer.entity.state.ItemDisplayEntityRenderState;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.world.entity.Display;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** Local choice of a server-provided alternate pose for a fixed transient item display. */
public final class ItemDisplayAlternatives {
    private static final String KEY = "moddedmc:item_display_alternative";

    private ItemDisplayAlternatives() {}

    record Pose(String namespace, String option, Vector3f offset, Quaternionf rotation,
                float scale, ItemDisplayContext context) {}

    static Pose parse(CompoundTag spec) {
        String preference = spec.getStringOr("preference", "");
        int colon = preference.indexOf(':');
        if (preference.length() > 128 || colon <= 0) return null;
        String namespace = preference.substring(0, colon);
        String option = preference.substring(colon + 1);
        if (!namespace.matches("[a-z0-9_][a-z0-9_.-]{0,63}") || namespace.contains("..")
                || !option.matches("[a-z0-9_.-]{1,128}")) return null;
        var translation = spec.getListOrEmpty("translation");
        var rotation = spec.getListOrEmpty("left_rotation");
        if (translation.size() != 3 || rotation.size() != 4) return null;
        float[] t = new float[3], q = new float[4];
        for (int i = 0; i < t.length; i++) {
            t[i] = translation.getFloatOr(i, Float.NaN);
            if (!(Math.abs(t[i]) <= 16)) return null;
        }
        float length = 0;
        for (int i = 0; i < q.length; i++) {
            q[i] = rotation.getFloatOr(i, Float.NaN);
            length += q[i] * q[i];
        }
        if (!(length >= 0.999f && length <= 1.001f)) return null;
        float scale = spec.getFloatOr("scale", Float.NaN);
        int context = spec.getIntOr("context", -1);
        if (!(scale >= 0 && scale <= 64) || context < 0 || context > 9) return null;
        return new Pose(namespace, option, new Vector3f(t[0], t[1], t[2]),
                new Quaternionf(q[0], q[1], q[2], q[3]), scale, ItemDisplayContext.BY_ID.apply(context));
    }

    public static ItemDisplayContext apply(ItemStack stack, ItemDisplayEntityRenderState state,
                                           ItemDisplayContext original) {
        if (!Companion.negotiated() || state.renderState == null
                || state.renderState.billboardConstraints() != Display.BillboardConstraints.FIXED) return original;
        var data = stack.get(DataComponents.CUSTOM_DATA);
        if (data == null) return original;
        var spec = data.copyTag().getCompound(KEY).orElse(null);
        if (spec == null) return original;
        var pose = parse(spec);
        if (pose == null || ClientVisualPreferences.enabled(pose.namespace(), pose.option())) return original;

        var base = state.renderState;
        var current = base.transformation().get(state.interpolationProgress);
        // Vanilla applies the fixed entity orientation before the local transform.
        // Convert the world-axis offset to that local space; leave the entity untouched.
        var offset = new Quaternionf().rotationYXZ(-state.entityYRot * (float) Math.PI / 180,
                state.entityXRot * (float) Math.PI / 180, 0).invert().transform(new Vector3f(pose.offset()));
        var alternative = new Transformation(new Vector3f(current.translation()).add(offset),
                pose.rotation(), new Vector3f(pose.scale()), current.rightRotation());
        state.renderState = new Display.RenderState(Display.GenericInterpolator.constant(alternative),
                base.billboardConstraints(), base.brightnessOverride(), base.shadowRadius(), base.shadowStrength(),
                base.glowColorOverride());
        return pose.context();
    }
}
