package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.PotatoCannonPresentation;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import net.minecraft.client.renderer.state.level.PlayerRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.util.Mth;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(FirstPersonHandsAndItemsRenderer.class)
abstract class PotatoCannonFirstPersonMixin {
    @Invoker("renderPlayerHand")
    abstract void moddedmc$renderPlayerHand(PoseStack pose, SubmitNodeCollector collector, int light,
            HumanoidArm arm, PlayerRenderState player);

    @Inject(method = "submitArmWithItem", at = @At("HEAD"), cancellable = true)
    private void moddedmc$renderCannon(PlayerRenderState player, FirstPersonHandsAndItemsRenderState hands,
            float partial, float pitch, InteractionHand hand, float swing, ItemStack stack,
            float equip, PoseStack pose, SubmitNodeCollector collector, int light, CallbackInfo ci) {
        var avatar = player.avatarRenderState;
        if (!Companion.negotiated() || hands.isScoping || avatar == null || !PotatoCannonPresentation.matches(stack)) return;
        boolean main = hand == InteractionHand.MAIN_HAND;
        var arm = main ? avatar.mainArm : avatar.mainArm.getOpposite();
        float flip = arm == HumanoidArm.RIGHT ? 1 : -1;
        float recoil = PotatoCannonPresentation.recoil(hand, partial);
        float equipProgress = recoil > 0.01f ? 0 : equip;

        float rootSwing = Mth.sqrt(swing);
        float swingCurve = Mth.sin(rootSwing * Mth.PI);
        float x = flip * (-0.3f * swingCurve + 0.54f);
        float y = 0.4f * Mth.sin(rootSwing * 2 * Mth.PI) - 0.4f - 0.6f * equipProgress;
        float z = -0.4f * Mth.sin(swing * Mth.PI) - 0.72f + recoil;
        float yaw = flip * swingCurve * 70;
        float roll = flip * Mth.sin(swing * swing * Mth.PI) * -20;

        // Create's hand transform starts with the vanilla swing pose.
        pose.pushPose();
        pose.translate(x, y, z + 0.3f);
        pose.rotateDegrees(Axis.YP, flip * 75);
        pose.rotateDegrees(Axis.YP, yaw);
        pose.rotateDegrees(Axis.ZP, roll);
        pose.translate(-flip, 3.6f, 3.5f);
        pose.rotateDegrees(Axis.ZP, flip * 120);
        pose.rotateDegrees(Axis.XP, 200);
        pose.rotateDegrees(Axis.YP, flip * -135);
        pose.translate(flip * 5.6f, 0, 0);
        pose.rotateDegrees(Axis.YP, flip * 40);
        pose.translate(flip * -0.09f, -0.275f, -0.25f);
        pose.rotateDegrees(Axis.ZP, flip * -10);
        moddedmc$renderPlayerHand(pose, collector, light, arm, player);
        pose.popPose();

        pose.pushPose();
        pose.translate(x, y, z - 0.1f);
        pose.rotateDegrees(Axis.YP, yaw);
        pose.rotateDegrees(Axis.ZP, roll);
        pose.translate(flip * -0.1f, 0, 0.14f);
        pose.scale(0.75f, 0.75f, 0.75f);
        pose.rotateDegrees(Axis.XP, recoil * 80);
        var item = main ? hands.mainHandRenderState : hands.offHandRenderState;
        item.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, 0);
        pose.popPose();
        ci.cancel();
    }
}
