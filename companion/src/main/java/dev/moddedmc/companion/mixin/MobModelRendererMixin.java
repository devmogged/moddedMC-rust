package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.EquipmentOverlays;
import dev.moddedmc.companion.CustomEffectGlows;
import dev.moddedmc.companion.MobModels;
import dev.moddedmc.companion.MobEquipmentAnchors;
import dev.moddedmc.companion.MobPresentation;
import net.minecraft.client.model.EntityModel;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.animal.equine.HorseModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.state.HorseRenderState;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.texture.UvMapping;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Pose;
import net.minecraft.world.entity.LivingEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LivingEntityRenderer.class)
abstract class MobModelRendererMixin {
    private static final String SUBMIT = "submit(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V";

    @Shadow protected EntityModel<?> model;
    @Shadow protected abstract void scale(LivingEntityRenderState state, PoseStack pose);
    @Shadow protected abstract boolean shouldRenderLayers(LivingEntityRenderState state);
    @Shadow public abstract Identifier getTextureLocation(LivingEntityRenderState state);

    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;F)V", at = @At("TAIL"))
    private void moddedmc$extractModel(LivingEntity entity, LivingEntityRenderState state, float delta, CallbackInfo ci) {
        var equipment = (MobEquipmentAnchors.Holder) state;
        equipment.moddedmc$equipmentAnchors(null);
        var presentation = MobPresentation.state(entity);
        ((CustomEffectGlows.Holder) state).moddedmc$effectGlow(CustomEffectGlows.color(entity, delta));
        var horizontal = MobPresentation.Horizontal.of(entity, presentation);
        ((MobPresentation.HorizontalHolder) state).moddedmc$horizontal(horizontal);
        var frame = MobModels.frame(entity, presentation, state, delta);
        ((MobModels.Holder) state).moddedmc$mobFrame(frame);
        MobEquipmentAnchors.extract(equipment, frame, entity);
        // A model with its own death timer still gets the short hit flash.
        if (frame != null && frame.definition().customDeathAnimation() && state.deathTime > 0) {
            state.deathTime = 0;
            state.hasRedOverlay = entity.hurtTime > 0;
        }
        if (horizontal != null) {
            state.pose = Pose.STANDING;
            state.bedOrientation = null;
            state.bodyRot = 0;
            state.yRot = 0;
            state.xRot = 0;
        }
    }

    @Inject(method = SUBMIT, at = @At(value = "INVOKE",
            target = "Lcom/mojang/blaze3d/vertex/PoseStack;pushPose()V", shift = At.Shift.AFTER))
    private void moddedmc$layActor(LivingEntityRenderState state, PoseStack pose, SubmitNodeCollector collector,
                                  CameraRenderState camera, CallbackInfo ci) {
        var horizontal = ((MobPresentation.HorizontalHolder) state).moddedmc$horizontal();
        if (horizontal == null) return;
        float direction = horizontal.faceDown() ? 1 : -1;
        pose.rotate(Axis.YP.rotationDegrees(-horizontal.yaw()));
        pose.rotate(Axis.XP.rotationDegrees(direction * 90));
        pose.translate(0.0, -1.0, -direction * 2.01 / 16.0);
    }

    @Redirect(method = SUBMIT, at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/entity/LivingEntityRenderer;scale(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;)V"))
    private void moddedmc$scaleModel(LivingEntityRenderer<?, ?, ?> renderer, LivingEntityRenderState state, PoseStack pose) {
        var frame = ((MobModels.Holder) state).moddedmc$mobFrame();
        if (frame == null) {
            scale(state, pose);
        } else {
            float scale = frame.definition().scale();
            pose.scale(scale, scale, scale);
        }
    }

    @Redirect(method = SUBMIT, at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/entity/LivingEntityRenderer;shouldRenderLayers(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;)Z"))
    private boolean moddedmc$carrierLayers(LivingEntityRenderer<?, ?, ?> renderer, LivingEntityRenderState state) {
        return ((MobModels.Holder) state).moddedmc$mobFrame() == null && shouldRenderLayers(state);
    }

    @Inject(method = SUBMIT,
            at = @At(value = "INVOKE", target = "Lcom/mojang/blaze3d/vertex/PoseStack;popPose()V"))
    private void moddedmc$equipmentOverlays(LivingEntityRenderState state, PoseStack pose,
                                            SubmitNodeCollector collector, CameraRenderState camera, CallbackInfo ci) {
        if (((MobModels.Holder) state).moddedmc$mobFrame() != null || !shouldRenderLayers(state)) return;
        if (state instanceof HumanoidRenderState humanoid && model instanceof HumanoidModel<?> armorModel) {
            EquipmentOverlays.humanoid(armorModel, humanoid, pose, collector);
        } else if (state instanceof HorseRenderState horse && model instanceof HorseModel) {
            EquipmentOverlays.horse(horse, pose, collector);
        }
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    @Redirect(method = SUBMIT, at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/SubmitNodeCollector;submitModel(Lnet/minecraft/client/model/Model;Ljava/lang/Object;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/rendertype/RenderType;IIILnet/minecraft/client/renderer/texture/UvMapping;I)V"))
    private void moddedmc$submitModel(SubmitNodeCollector collector, Model model, Object state, PoseStack pose,
                                      RenderType type, int light, int overlay, int tint, UvMapping uv, int outline) {
        var living = (LivingEntityRenderState) state;
        int glow = ((CustomEffectGlows.Holder) living).moddedmc$effectGlow();
        var frame = ((MobModels.Holder) living).moddedmc$mobFrame();
        if (frame == null) {
            collector.submitModel(model, state, pose, type, light, overlay, tint, uv, outline);
            if (glow != 0) CustomEffectGlows.submit(model, state, pose, getTextureLocation(living), uv, glow);
            return;
        }
        var texture = frame.texture();
        RenderType replacement = !living.isInvisible ? RenderTypes.entityCutout(texture)
                : !living.isInvisibleToPlayer ? RenderTypes.entityTranslucent(texture)
                : RenderTypes.outline(texture);
        int color = living.isInvisible && !living.isInvisibleToPlayer ? 0x26ffffff : -1;
        collector.submitModel(frame.definition().model(), frame, pose, replacement, light, overlay, color, null, outline);
        if (glow != 0) CustomEffectGlows.submit(frame.definition().model(), frame, pose, texture, null, glow);
        if (!living.isInvisible && frame.overlay() != null) {
            collector.submitModel(frame.definition().model(), frame, pose,
                    frame.definition().overlayMode().renderType(frame.overlay()), light, overlay, color, null, 0);
        }
        if (!living.isInvisible) {
            frame.definition().materials().forEach((name, material) -> {
                int alpha = material.alpha(frame);
                if (alpha == 0) return;
                // Submit glow and ghost layers after the opaque body.
                boolean additive = material.mode() == MobModels.MaterialMode.ADDITIVE;
                boolean unlit = additive || material.mode() == MobModels.MaterialMode.TRANSLUCENT_EMISSIVE;
                var pass = unlit ? collector.order(1) : collector;
                var layer = frame.forMaterial(name);
                pass.submitModel(frame.definition().model(), layer, pose,
                        material.renderType(), light, unlit ? OverlayTexture.NO_OVERLAY : overlay,
                        (alpha << 24) | 0xffffff, material.uvMapping(frame), additive ? outline : 0);
                if (glow != 0) CustomEffectGlows.submit(frame.definition().model(), layer, pose,
                        material.texture(), material.uvMapping(frame), glow);
            });
            MobModels.submitAttachments(frame, pose, collector, light, overlay, outline);
            MobEquipmentAnchors.submit(((MobEquipmentAnchors.Holder) living).moddedmc$equipmentAnchors(),
                    frame, pose, collector, light, overlay, outline);
        }
    }
}
