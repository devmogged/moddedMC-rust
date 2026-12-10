package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import dev.moddedmc.companion.MobModels;
import net.minecraft.client.renderer.entity.EntityRenderer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

/** Use the pack's absolute radius before vanilla extracts the shadow pieces. */
@Mixin(EntityRenderer.class)
abstract class MobShadowMixin {
    @WrapOperation(method = "extractShadow", at = @At(value = "INVOKE", target =
            "Lnet/minecraft/client/renderer/entity/EntityRenderer;getShadowRadius(Lnet/minecraft/client/renderer/entity/state/EntityRenderState;)F"))
    private float moddedmc$shadowRadius(EntityRenderer<?, ?> renderer, EntityRenderState state,
                                        Operation<Float> original) {
        if (state instanceof MobModels.Holder holder) {
            var frame = holder.moddedmc$mobFrame();
            if (frame != null && frame.definition().shadowRadius() != null)
                return frame.definition().shadowRadius();
        }
        return original.call(renderer, state);
    }
}
