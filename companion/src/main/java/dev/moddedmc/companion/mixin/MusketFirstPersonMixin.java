package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.MusketPresentation;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import net.minecraft.client.renderer.state.level.PlayerRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.component.DataComponents;
import net.minecraft.util.Mth;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(FirstPersonHandsAndItemsRenderer.class)
abstract class MusketFirstPersonMixin {
    @Inject(method = "submitArmWithItem", at = @At("HEAD"), cancellable = true)
    private void moddedmc$renderGun(PlayerRenderState player, FirstPersonHandsAndItemsRenderState hands,
            float partial, float pitch, InteractionHand hand, float swing, ItemStack stack,
            float equip, PoseStack pose, SubmitNodeCollector collector, int light, CallbackInfo ci) {
        var avatar = player.avatarRenderState;
        if (hands.isScoping || avatar == null || !MusketPresentation.gun(stack)) return;
        boolean main = hand == InteractionHand.MAIN_HAND;
        var arm = main ? avatar.mainArm : avatar.mainArm.getOpposite();
        float sign = arm == HumanoidArm.RIGHT ? 1 : -1;
        pose.pushPose();
        if (!MusketPresentation.canUseHand(stack, hands.mainHandItem, main)) {
            pose.translate(sign * 0.5, -0.5 - 0.6 * equip, -0.7);
            pose.rotateDegrees(Axis.XP, 70);
        } else {
            pose.translate(sign * 0.15, -0.25, -0.35);
            if (swing > 0) {
                float sharp = Mth.sin(Mth.sqrt(swing) * Mth.PI);
                float normal = Mth.sin(swing * Mth.PI);
                if (stack.get(DataComponents.ITEM_MODEL).getPath().equals("musket_with_bayonet")) {
                    pose.translate(sign * -0.05 * normal, 0, 0.05 - 0.3 * sharp);
                    pose.rotateDegrees(Axis.YP, 5 * sharp);
                } else {
                    pose.translate(sign * 0.05 * (1 - normal), 0.05 * (1 - normal), 0.05 - 0.4 * sharp);
                    pose.rotateDegrees(Axis.XP, 180 + sign * 20 * (1 - sharp));
                }
            } else if (avatar.isUsingItem && avatar.useItemHand == hand) {
                moddedmc$reload(stack, avatar.ticksUsingItem, sign, pose);
            } else {
                pose.translate(0, -0.6 * equip, 0);
            }
        }
        var item = main ? hands.mainHandRenderState : hands.offHandRenderState;
        item.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, 0);
        pose.popPose();
        ci.cancel();
    }

    private static void moddedmc$reload(ItemStack stack, float elapsed, float sign, PoseStack pose) {
        var timing = MusketPresentation.reloadTiming(stack);
        if (elapsed >= timing.duration(stack) + 5) return;
        float usingTicks = Math.max(0, elapsed - 1);
        int savedStage = Math.max(1, MusketPresentation.reloadStage(stack));
        int stage = savedStage + (int)(usingTicks / timing.ticks());
        float stageTick = usingTicks % timing.ticks();
        float ram = 0;
        if (stage > savedStage && stage <= timing.stages() && stageTick < 4)
            ram = (4 - stageTick) / 4;
        if (stage < timing.stages() && stageTick >= timing.ticks() - 2)
            ram = Mth.sin((float)Math.PI / 2 * Mth.sqrt((stageTick - timing.ticks() + 2) / 2));
        pose.translate(0, -0.3, 0.05 + 0.025 * ram);
        pose.rotateDegrees(Axis.XP, 60);
        pose.rotateDegrees(Axis.ZP, sign * 10);
        switch (stack.get(DataComponents.ITEM_MODEL).getPath()) {
            case "blunderbuss" -> pose.translate(0, 0, -0.06);
            case "pistol" -> pose.translate(0, 0, -0.12);
            default -> { }
        }
    }
}
