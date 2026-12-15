package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.framegraph.FrameGraphBuilder;
import com.mojang.blaze3d.framegraph.FramePass;
import com.mojang.blaze3d.resource.GraphicsResourceAllocator;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import dev.moddedmc.companion.DistantTerrainRenderer;
import net.minecraft.client.renderer.GameRenderer;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.LevelTargetBundle;
import net.minecraft.client.renderer.chunk.ChunkSectionsToRender;
import net.minecraft.client.renderer.feature.FeatureRenderDispatcher;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import org.joml.Vector4f;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LevelRenderer.class)
abstract class DistantTerrainLevelMixin {
    @Shadow @Final private GameRenderer gameRenderer;
    @Shadow @Final private LevelTargetBundle targets;
    @Shadow @Final private LevelRenderState levelRenderState;
    @Unique private final Vector4f moddedmc$lodFogColor = new Vector4f(1.0f, 1.0f, 1.0f, 1.0f);

    @Inject(method = "render", at = @At("HEAD"))
    private void moddedmc$captureLodFogColor(
            GraphicsResourceAllocator allocator,
            boolean blockOutline,
            CameraRenderState camera,
            GpuBufferSlice fog,
            Vector4f fogColor,
            boolean sky,
            boolean translucent,
            CallbackInfo ci) {
        if (fogColor != null) {
            this.moddedmc$lodFogColor.set(fogColor);
        }
    }

    @Inject(method = "addMainPass", at = @At("HEAD"))
    private void moddedmc$addDistantTerrainPass(
            FrameGraphBuilder frameGraph,
            FeatureRenderDispatcher.PreparedFrame features,
            GpuBufferSlice fog,
            ChunkSectionsToRender chunks,
            boolean translucent,
            CallbackInfo ci) {
        var camera = this.levelRenderState.cameraRenderState;
        if (!DistantTerrainRenderer.shouldRender(camera)) return;
        FramePass pass = frameGraph.addPass("moddedmc_distant_terrain");
        this.targets.main = pass.readsAndWrites(this.targets.main);
        Vector4f fogCopy = new Vector4f(this.moddedmc$lodFogColor);
        pass.executes(() -> DistantTerrainRenderer.render(
                this.gameRenderer.mainRenderTarget(), camera, fog, fogCopy));
    }

    @Inject(method = "close", at = @At("HEAD"))
    private void moddedmc$closeDistantTerrain(CallbackInfo ci) {
        DistantTerrainRenderer.close();
    }
}
