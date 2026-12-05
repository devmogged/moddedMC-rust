package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.MobModels;
import dev.moddedmc.companion.MobPresentation;
import net.minecraft.client.model.Model;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.UvMapping;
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

    @Shadow protected abstract void scale(LivingEntityRenderState state, PoseStack pose);
    @Shadow protected abstract boolean shouldRenderLayers(LivingEntityRenderState state);

    @Inject(method = "extractRenderState(Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;F)V", at = @At("TAIL"))
    private void moddedmc$extractModel(LivingEntity entity, LivingEntityRenderState state, float delta, CallbackInfo ci) {
        ((MobModels.Holder) state).moddedmc$mobFrame(MobModels.frame(MobPresentation.state(entity), state, delta));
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

    @SuppressWarnings({"rawtypes", "unchecked"})
    @Redirect(method = SUBMIT, at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/SubmitNodeCollector;submitModel(Lnet/minecraft/client/model/Model;Ljava/lang/Object;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/rendertype/RenderType;IIILnet/minecraft/client/renderer/texture/UvMapping;I)V"))
    private void moddedmc$submitModel(SubmitNodeCollector collector, Model model, Object state, PoseStack pose,
                                      RenderType type, int light, int overlay, int tint, UvMapping uv, int outline) {
        var living = (LivingEntityRenderState) state;
        var frame = ((MobModels.Holder) living).moddedmc$mobFrame();
        if (frame == null) {
            collector.submitModel(model, state, pose, type, light, overlay, tint, uv, outline);
            return;
        }
        var texture = frame.texture();
        RenderType replacement = !living.isInvisible ? RenderTypes.entityCutout(texture)
                : !living.isInvisibleToPlayer ? RenderTypes.entityTranslucent(texture)
                : RenderTypes.outline(texture);
        int color = living.isInvisible && !living.isInvisibleToPlayer ? 0x26ffffff : -1;
        collector.submitModel(frame.definition().model(), frame, pose, replacement, light, overlay, color, null, outline);
        if (!living.isInvisible && frame.overlay() != null) {
            collector.submitModel(frame.definition().model(), frame, pose,
                    RenderTypes.entityTranslucent(frame.overlay()), light, overlay, color, null, 0);
        }
    }
}
