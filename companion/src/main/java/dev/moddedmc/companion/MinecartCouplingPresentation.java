package dev.moddedmc.companion;

import com.mojang.math.Transformation;
import net.minecraft.client.renderer.entity.state.DisplayEntityRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Display;
import net.minecraft.world.entity.vehicle.minecart.AbstractMinecart;
import net.minecraft.world.entity.vehicle.minecart.OldMinecartBehavior;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** Real ordinary cart interpolation; server displays supply only exact graph identity. */
public final class MinecartCouplingPresentation {
    private static final String MARKER = "create:minecart_coupling";
    private static final String PREFIX = "create:moddedmc/parts/minecart_coupling/";
    private static final String[] MODELS = {
            PREFIX + "attachment", PREFIX + "ring",
            PREFIX + "attachment", PREFIX + "ring", PREFIX + "connector"
    };

    private MinecartCouplingPresentation() {}

    public static boolean owns(ItemStack stack, CompoundTag tag) {
        if (!Companion.negotiated() || tag == null || !tag.contains(MARKER)) return false;
        var model = stack.get(DataComponents.ITEM_MODEL);
        if (model == null) return false;
        String id = model.toString();
        return id.equals(MODELS[0]) || id.equals(MODELS[1]) || id.equals(MODELS[4]);
    }

    private static AbstractMinecart cart(Display.ItemDisplay display, CompoundTag relation,
            String endpoint) {
        int id = relation.getIntOr(endpoint + "_id", -1);
        var bits = relation.getIntArray(endpoint).orElse(null);
        if (id <= 0 || bits == null || bits.length != 4) return null;
        if (!(display.level().getEntity(id) instanceof AbstractMinecart cart)
                || cart.level() != display.level() || cart.isRemoved() || !cart.isAlive()) return null;
        long high = ((long) bits[0] << 32) | Integer.toUnsignedLong(bits[1]);
        long low = ((long) bits[2] << 32) | Integer.toUnsignedLong(bits[3]);
        return cart.getUUID().getMostSignificantBits() == high
                && cart.getUUID().getLeastSignificantBits() == low ? cart : null;
    }

    public static boolean apply(Display.ItemDisplay display, DisplayEntityRenderState state,
            ItemStack stack, CompoundTag tag, float partial) {
        var relation = tag.getCompound(MARKER).orElse(null);
        var model = stack.get(DataComponents.ITEM_MODEL);
        if (relation == null || model == null || state.renderState == null
                || state.renderState.billboardConstraints() != Display.BillboardConstraints.FIXED) return false;
        int part = relation.getIntOr("part", -1);
        if (part < 0 || part >= MODELS.length || !MODELS[part].equals(model.toString())) return false;
        var first = cart(display, relation, "first");
        var second = cart(display, relation, "second");
        if (first == null || second == null || first == second) return false;
        var firstLightPos = BlockPos.containing(first.getBoundingBox().getCenter());
        var secondLightPos = BlockPos.containing(second.getBoundingBox().getCenter());
        if (!display.level().hasChunkAt(firstLightPos) || !display.level().hasChunkAt(secondLightPos)) return false;
        var a = sample(first, partial);
        var b = sample(second, partial);
        if (a == null || b == null) return false;
        var geometry = MinecartCouplingGeometry.part(a, b, part);
        if (geometry == null) return false;

        int lightA = LightCoordsUtil.getLightCoords(display.level(), firstLightPos);
        int lightB = LightCoordsUtil.getLightCoords(display.level(), secondLightPos);
        state.lightCoords = part < 2 ? lightA : part < 4 ? lightB
                : LightCoordsUtil.pack((LightCoordsUtil.block(lightA) + LightCoordsUtil.block(lightB)) / 2,
                        (LightCoordsUtil.sky(lightA) + LightCoordsUtil.sky(lightB)) / 2);
        var transform = displayTransform(geometry, state.x, state.y, state.z, state.entityYRot, state.entityXRot);
        var previous = state.renderState;
        state.renderState = new Display.RenderState(ignored -> transform,
                previous.billboardConstraints(), previous.brightnessOverride(), previous.shadowRadius(),
                previous.shadowStrength(), previous.glowColorOverride());
        return true;
    }

    /** Invert the fixed entity orientation and the item renderer's Y half-turn.
     * Model vertices use the item-centered origin, whereas release partials use
     * the authored block origin. Keep the nonuniform scale in that local basis. */
    static Transformation displayTransform(MinecartCouplingGeometry.Part part,
            double x, double y, double z, float entityYaw, float entityPitch) {
        var outer = new Quaternionf().rotationYXZ((float) Math.toRadians(-entityYaw),
                (float) Math.toRadians(entityPitch), 0);
        var center = part.rotation().transform(new Vector3f(part.scale()).mul(0.5f))
                .add((float) (part.position().x - x), (float) (part.position().y - y),
                        (float) (part.position().z - z));
        var translation = outer.transformInverse(center);
        var rotation = new Quaternionf(outer).invert().mul(part.rotation()).rotateY((float) Math.PI);
        return new Transformation(translation, rotation, part.scale(), new Quaternionf());
    }

    private static MinecartCouplingGeometry.Sample sample(AbstractMinecart cart, float partial) {
        // Create 6.0.10 renders the ordinary old rail behavior. The experimental
        // behavior has different rail geometry and is not silently substituted.
        if (!(cart.getBehavior() instanceof OldMinecartBehavior rails)) return null;
        var position = new Vec3(Mth.lerp(partial, cart.xOld, cart.getX()),
                Mth.lerp(partial, cart.yOld, cart.getY()), Mth.lerp(partial, cart.zOld, cart.getZ()));
        float yaw = Mth.lerp(partial, cart.yRotO, cart.getYRot());
        float pitch = Mth.lerp(partial, cart.xRotO, cart.getXRot());
        float roll = cart.getHurtTime() - partial;
        float amplifier = Math.max(0, cart.getDamage() - partial);
        roll = roll > 0 ? Mth.sin(roll) * roll * amplifier / 10.0F * cart.getHurtDir() : 0;
        if (!Float.isFinite(yaw) || !Float.isFinite(pitch) || !Float.isFinite(roll)
                || !Double.isFinite(position.x) || !Double.isFinite(position.y)
                || !Double.isFinite(position.z)) return null;
        var rail = rails.getPos(position.x, position.y, position.z);
        var front = rail == null ? null : rails.getPosOffs(position.x, position.y, position.z, (double) 0.3F);
        var back = rail == null ? null : rails.getPosOffs(position.x, position.y, position.z, (double) -0.3F);
        return new MinecartCouplingGeometry.Sample(cart.getId(), cart.position(), position,
                yaw, pitch, roll, rail, front, back);
    }
}
