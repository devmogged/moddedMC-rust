package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.PlayerAfterimages;
import net.minecraft.client.model.EntityModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LivingEntityRenderer.class)
abstract class PlayerAfterimageMixin {
    @Shadow protected EntityModel<LivingEntityRenderState> model;
    @Shadow protected abstract void setupRotations(LivingEntityRenderState state, PoseStack pose, float yaw, float scale);
    @Shadow protected abstract void scale(LivingEntityRenderState state, PoseStack pose);
    @Shadow public abstract Identifier getTextureLocation(LivingEntityRenderState state);

    @Inject(method = "submit(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At("TAIL"))
    private void moddedmc$afterimages(LivingEntityRenderState state, PoseStack pose, SubmitNodeCollector collector,
                                     CameraRenderState camera, CallbackInfo ci) {
        if (!(state instanceof AvatarRenderState avatar) || state.isInvisible) return;
        float partial = state.ageInTicks - (float)Math.floor(state.ageInTicks);
        var echoes = PlayerAfterimages.echoes(avatar.id, new Vec3(state.x, state.y, state.z), partial);
        if (echoes.isEmpty()) return;
        var type = RenderTypes.entityTranslucent(getTextureLocation(state));
        for (var echo : echoes) {
            pose.pushPose();
            try {
                pose.translate(echo.offset().x, echo.offset().y, echo.offset().z);
                pose.scale(state.scale, state.scale, state.scale);
                setupRotations(state, pose, state.bodyRot, state.scale);
                pose.scale(-1, -1, 1);
                scale(state, pose);
                pose.translate(0, -1.501f, 0);
                int tint = (Math.round(echo.alpha() * 255) << 24) | 0xff6b85;
                collector.submitModel(model, state, pose, type, state.lightCoords,
                        OverlayTexture.NO_OVERLAY, tint, null, EntityRenderState.NO_OUTLINE);
            } finally {
                pose.popPose();
            }
        }
    }
}
