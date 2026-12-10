package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MeasurementTools;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.state.level.BlockOutlineRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.ModifyVariable;

@Mixin(LevelRenderer.class)
abstract class MeasurementOutlineMixin {
    @ModifyVariable(method = "submitBlockOutline", at = @At("STORE"), ordinal = 0)
    private BlockOutlineRenderState moddedmc$measurementOutline(BlockOutlineRenderState original) {
        return MeasurementTools.outline(original);
    }

    @ModifyArg(method = "submitBlockOutline", at = @At(value = "INVOKE", ordinal = 1,
            target = "Lnet/minecraft/client/renderer/LevelRenderer;submitHitOutline(Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/rendertype/RenderType;Lnet/minecraft/client/renderer/state/level/BlockOutlineRenderState;IFZ)V"), index = 4)
    private int moddedmc$measurementColor(int original) {
        return MeasurementTools.outlineColor(original);
    }
}
