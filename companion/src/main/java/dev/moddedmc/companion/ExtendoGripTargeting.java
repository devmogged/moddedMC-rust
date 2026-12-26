package dev.moddedmc.companion;

import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.decoration.ItemFrame;
import net.minecraft.world.entity.projectile.ProjectileUtil;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;

/** The held Create grip extends the ordinary entity pick on an actual interaction key press. */
public final class ExtendoGripTargeting {
    private static final Identifier GRIP = Identifier.fromNamespaceAndPath("create", "extendo_grip");

    private ExtendoGripTargeting() {}

    private static boolean isGrip(ItemStack stack) {
        return !stack.isEmpty() && GRIP.equals(stack.get(DataComponents.ITEM_MODEL));
    }

    public static EntityHitResult pickOnClick(Minecraft client) {
        var player = client.player;
        if (!Companion.negotiated() || client.level == null || player == null
                || player.isSpectator() || !player.isAlive()
                || (!isGrip(player.getMainHandItem()) && !isGrip(player.getOffhandItem()))) return null;
        if (client.hitResult instanceof BlockHitResult
                && client.hitResult.getType() != HitResult.Type.MISS) return null;

        // The server supplies the actual held block-interaction range. The host still
        // checks its own live equipment, target, range and line of sight on the ordinary packet.
        double range = player.blockInteractionRange();
        if (!player.isCreative()) range -= 0.5;
        if (!(range > 0.0) || !Double.isFinite(range)) return null;
        float partial = client.getDeltaTracker().getGameTimeDeltaPartialTick(
                !client.level.tickRateManager().isEntityFrozen(player));
        var eye = player.getEyePosition(partial);
        var direction = player.getViewVector(1.0F);
        var displacement = direction.scale(range);
        var hit = ProjectileUtil.getEntityHitResult(
                player, eye, eye.add(displacement),
                player.getBoundingBox().expandTowards(displacement).inflate(1.0),
                entity -> !entity.isSpectator() && entity.isPickable(), range * range);
        if (hit == null) return null;
        if (eye.distanceToSqr(hit.getLocation()) < range * range
                || client.hitResult == null || client.hitResult.getType() == HitResult.Type.MISS) {
            client.hitResult = hit;
            var entity = hit.getEntity();
            if (entity instanceof LivingEntity || entity instanceof ItemFrame) {
                client.crosshairPickEntity = entity;
            }
            return hit;
        }
        return null;
    }

    /** Authorize only the exact ray admitted by this same ordinary use press. */
    public static boolean acceptsUseRange(Minecraft client, LocalPlayer player, Entity target,
                                          EntityHitResult admitted) {
        if (admitted == null || client.hitResult != admitted || admitted.getEntity() != target
                || !Companion.negotiated() || client.level == null || client.player != player
                || player.level() != client.level || player.isSpectator() || !player.isAlive()
                || target.level() != client.level || target.isRemoved()
                || target.isSpectator() || !target.isPickable()
                || (!isGrip(player.getMainHandItem()) && !isGrip(player.getOffhandItem()))) return false;
        double range = player.blockInteractionRange();
        if (!player.isCreative()) range -= 0.5;
        if (!(range > 0.0) || !Double.isFinite(range)) return false;
        float partial = client.getDeltaTracker().getGameTimeDeltaPartialTick(
                !client.level.tickRateManager().isEntityFrozen(player));
        return player.getEyePosition(partial).distanceToSqr(admitted.getLocation()) <= range * range;
    }
}
