package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MeasurementTools;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.state.level.BlockOutlineRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyVariable;

@Mixin(LevelRenderer.class)
abstract class MeasurementOutlineMixin {
    @ModifyVariable(method = "submitBlockOutline", at = @At("STORE"), ordinal = 0)
    private BlockOutlineRenderState moddedmc$measurementOutline(BlockOutlineRenderState original) {
        return MeasurementTools.outline(original);
    }
}
