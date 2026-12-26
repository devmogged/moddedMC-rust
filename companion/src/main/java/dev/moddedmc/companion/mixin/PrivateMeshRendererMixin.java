package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.ChassisRangePreview;
import dev.moddedmc.companion.HeldRangeOutlines;
import dev.moddedmc.companion.SymmetryMirrorPresentation;
import dev.moddedmc.companion.PrivateMeshes;
import dev.moddedmc.companion.WorldMeshes;
import dev.moddedmc.companion.TimedBlockModels;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LevelRenderer.class)
abstract class PrivateMeshRendererMixin {
    @Inject(method = "submitEntities", at = @At("TAIL"))
    private void moddedmc$privateMeshes(PoseStack pose, LevelRenderState state, SubmitNodeCollector collector, CallbackInfo ci) {
        PrivateMeshes.submit(pose, collector, state.cameraRenderState);
        WorldMeshes.submit(pose, collector, state.cameraRenderState);
        TimedBlockModels.submit(pose, collector, state.cameraRenderState);
        ChassisRangePreview.submit(pose, collector, state.cameraRenderState);
        HeldRangeOutlines.submit(pose, collector, state.cameraRenderState);
        SymmetryMirrorPresentation.submit(pose, collector, state.cameraRenderState);
    }
}
