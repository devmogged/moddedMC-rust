package dev.moddedmc.testkit.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.testkit.EntityPresentationProbe;
import dev.moddedmc.testkit.Observations;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.layers.RenderLayer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(LivingEntityRenderer.class)
abstract class LivingPresentationMixin {
    private static final String SUBMIT = "submit(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V";

    @WrapOperation(method = SUBMIT, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/renderer/entity/LivingEntityRenderer;getRenderType(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;ZZZ)Lnet/minecraft/client/renderer/rendertype/RenderType;"))
    private RenderType testkitBody(LivingEntityRenderer<?, ?, ?> renderer, LivingEntityRenderState state,
                                   boolean visible, boolean translucent, boolean outline, Operation<RenderType> original) {
        RenderType result = original.call(renderer, state, visible, translucent, outline);
        if (Observations.ENABLED) EntityPresentationProbe.body(state, result != null);
        return result;
    }

    @WrapOperation(method = SUBMIT, at = @At(value = "INVOKE", target =
        "Lnet/minecraft/client/renderer/entity/layers/RenderLayer;submit(Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;ILnet/minecraft/client/renderer/entity/state/EntityRenderState;FF)V"))
    private void testkitLayer(RenderLayer<?, ?> layer, PoseStack pose, SubmitNodeCollector collector,
                              int light, EntityRenderState state, float yaw, float pitch, Operation<Void> original) {
        original.call(layer, pose, collector, light, state, yaw, pitch);
        if (Observations.ENABLED) EntityPresentationProbe.layer(state, layer);
    }
}
