package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ArmorCatalog;
import dev.moddedmc.companion.MusketPresentation;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.renderer.entity.AbstractSkeletonRenderer;
import net.minecraft.client.renderer.entity.IllagerRenderer;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.entity.state.IllagerRenderState;
import net.minecraft.client.renderer.entity.state.SkeletonRenderState;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.monster.illager.AbstractIllager;
import net.minecraft.world.entity.monster.illager.Pillager;
import net.minecraft.world.entity.monster.skeleton.AbstractSkeleton;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(IllagerRenderer.class)
abstract class MusketIllagerPoseMixin {
    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/monster/illager/AbstractIllager;Lnet/minecraft/client/renderer/entity/state/IllagerRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$gunPose(AbstractIllager mob, IllagerRenderState state, float partial, CallbackInfo ci) {
        if (!(mob instanceof Pillager)) return;
        var hand = MusketPresentation.gunHand(mob);
        if (hand == null) return;
        state.mainArm = MusketPresentation.arm(mob, hand);
        boolean loading = mob.isUsingItem() && mob.getUsedItemHand() == hand;
        state.armPose = loading ? AbstractIllager.IllagerArmPose.CROSSBOW_CHARGE
                : AbstractIllager.IllagerArmPose.CROSSBOW_HOLD;
        if (loading) state.maxCrossbowChargeDuration = MusketPresentation.reloadTiming(mob.getUseItem()).duration(mob.getUseItem());
    }
}

@Mixin(AbstractSkeletonRenderer.class)
abstract class MusketSkeletonPoseMixin {
    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/monster/skeleton/AbstractSkeleton;Lnet/minecraft/client/renderer/entity/state/SkeletonRenderState;F)V",
            at = @At("TAIL"))
    private void moddedmc$gunPose(AbstractSkeleton mob, SkeletonRenderState state, float partial, CallbackInfo ci) {
        var hand = MusketPresentation.gunHand(mob);
        if (hand == null) return;
        state.isAggressive = false;
        if (mob.isUsingItem() && mob.getUsedItemHand() == hand) {
            if (MusketPresentation.arm(mob, hand) == HumanoidArm.RIGHT)
                state.rightArmPose = HumanoidModel.ArmPose.CROSSBOW_CHARGE;
            else
                state.leftArmPose = HumanoidModel.ArmPose.CROSSBOW_CHARGE;
            state.maxCrossbowChargeDuration = MusketPresentation.reloadTiming(mob.getUseItem()).duration(mob.getUseItem());
        }
    }
}

@Mixin(HumanoidModel.class)
abstract class MusketArmPoseMixin {
    @Inject(method = "setupAnim(Lnet/minecraft/client/renderer/entity/state/HumanoidRenderState;)V", at = @At("TAIL"))
    private void moddedmc$aimingArms(HumanoidRenderState state, CallbackInfo ci) {
        var entity = ArmorCatalog.wearer(state);
        if (entity == null || entity.isUsingItem() || (entity instanceof Mob mob && !mob.isAggressive())) return;
        var model = (HumanoidModel<?>)(Object)this;
        var head = model.getHead();
        for (var arm : HumanoidArm.values()) {
            boolean right = arm == HumanoidArm.RIGHT;
            var hand = entity.getMainArm() == arm ? InteractionHand.MAIN_HAND : InteractionHand.OFF_HAND;
            var stack = entity.getItemInHand(hand);
            var other = entity.getItemHeldByArm(arm.getOpposite());
            var part = model.getArm(arm);
            if (MusketPresentation.aiming(entity, stack)) {
                part.xRot = head.xRot + 0.1f - (float)Math.PI / 2 - (state.isCrouching ? 0.4f : 0);
                part.yRot = head.yRot + (right ? -0.3f : 0.3f);
            } else if (MusketPresentation.aiming(entity, other) && (!MusketPresentation.pistol(other) || stack.isEmpty())) {
                part.xRot = head.xRot - 1.5f - (state.isCrouching ? 0.4f : 0);
                part.yRot = head.yRot + (right ? -0.6f : 0.6f);
            }
        }
    }
}
