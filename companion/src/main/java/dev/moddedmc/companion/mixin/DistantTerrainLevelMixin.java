package dev.moddedmc.companion.mixin;

import com.mojang.renderpearl.api.commands.RenderPass;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.mojang.blaze3d.resource.GraphicsResourceAllocator;
import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.DistantTerrainRenderer;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LevelRenderer.class)
abstract class DistantTerrainLevelMixin {
    @Shadow @Final private LevelRenderState levelRenderState;

    // Buffer uploads are not allowed once the main pass has begun.
    @Inject(method = "render", at = @At("HEAD"))
    private void moddedmc$prepareDistantTerrain(GraphicsResourceAllocator allocator, boolean blockOutline,
            CameraRenderState camera, GpuBufferSlice fog, boolean consistentDepth, CallbackInfo ci) {
        DistantTerrainRenderer.prepare(camera);
    }

    // The sky is already behind this, or is blitted later wherever nothing was drawn.
    @Inject(method = "executeSolid", at = @At("TAIL"))
    private void moddedmc$drawDistantTerrain(CallbackInfo ci, @Local(argsOnly = true) RenderPass pass) {
        DistantTerrainRenderer.draw(pass, levelRenderState.cameraRenderState);
    }

    @Inject(method = "close", at = @At("HEAD"))
    private void moddedmc$closeDistantTerrain(CallbackInfo ci) {
        DistantTerrainRenderer.close();
    }
}
