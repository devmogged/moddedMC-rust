package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.testkit.EntityPresentationProbe;
import dev.moddedmc.testkit.Observations;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.EntityRenderDispatcher;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(EntityRenderDispatcher.class)
abstract class EntityPresentationMixin {
    @Inject(method = "extractEntity", at = @At("RETURN"))
    private void testkitExtracted(Entity entity, float delta, CallbackInfoReturnable<EntityRenderState> cir) {
        if (Observations.ENABLED)
            EntityPresentationProbe.extracted((EntityRenderDispatcher)(Object)this, entity, cir.getReturnValue());
    }

    @Inject(method = "submit", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/renderer/SubmitNodeCollector;submitFlame(Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/entity/state/EntityRenderState;Lorg/joml/Quaternionf;)V",
            shift = At.Shift.AFTER))
    private void testkitFlameSubmitted(EntityRenderState state, CameraRenderState camera, double x, double y,
                                       double z, PoseStack pose, SubmitNodeCollector collector, CallbackInfo ci) {
        if (Observations.ENABLED)
            EntityPresentationProbe.flameSubmitted(state);
    }

    @Inject(method = "submit", at = @At("RETURN"))
    private void testkitSubmitted(EntityRenderState state, CameraRenderState camera, double x, double y,
                                  double z, PoseStack pose, SubmitNodeCollector collector, CallbackInfo ci) {
        if (Observations.ENABLED) EntityPresentationProbe.submitted(state);
    }
}
