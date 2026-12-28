package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.MobModels;
import net.minecraft.client.renderer.entity.CodRenderer;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(CodRenderer.class)
abstract class CodModelRendererMixin {
    // Retain the living renderer's body and death rotations. The sway and
    // dry-land roll that follow belong to the vanilla fish model alone.
    @Inject(method = "setupRotations", cancellable = true, at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/renderer/entity/MobRenderer;setupRotations(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;FF)V",
            shift = At.Shift.AFTER))
    private void moddedmc$skipFishMotion(LivingEntityRenderState state, PoseStack pose,
                                         float bodyRot, float scale, CallbackInfo ci) {
        if (((MobModels.Holder) state).moddedmc$mobFrame() != null) ci.cancel();
    }
}
