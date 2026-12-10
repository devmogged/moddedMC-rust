package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.resource.GraphicsResourceAllocator;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import dev.moddedmc.companion.CustomEffectGlows;
import net.minecraft.client.renderer.GameRenderer;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.ShaderManager;
import net.minecraft.client.renderer.feature.FeatureRenderDispatcher;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import org.joml.Vector4f;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LevelRenderer.class)
abstract class EffectGlowLevelMixin {
    @Shadow @Final private GameRenderer gameRenderer;
    @Shadow @Final private FeatureRenderDispatcher featureRenderDispatcher;
    @Shadow @Final private ShaderManager shaderManager;

    @Inject(method = "render", at = @At("HEAD"))
    private void moddedmc$startEffectGlow(GraphicsResourceAllocator allocator, boolean blockOutline,
            CameraRenderState camera, GpuBufferSlice fog, Vector4f fogColor, boolean sky, boolean translucent, CallbackInfo ci) {
        CustomEffectGlows.begin();
    }

    @Inject(method = "render", at = @At(value = "INVOKE", target = "Lnet/minecraft/client/renderer/feature/FeatureRenderDispatcher$PreparedFrame;close()V", shift = At.Shift.AFTER))
    private void moddedmc$finishEffectGlow(GraphicsResourceAllocator allocator, boolean blockOutline,
            CameraRenderState camera, GpuBufferSlice fog, Vector4f fogColor, boolean sky, boolean translucent, CallbackInfo ci) {
        CustomEffectGlows.render(allocator, featureRenderDispatcher, shaderManager, gameRenderer.mainRenderTarget(), camera);
    }

    @Inject(method = "close", at = @At("HEAD"))
    private void moddedmc$closeEffectGlow(CallbackInfo ci) { CustomEffectGlows.close(); }
}
