package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.NativeContainerPresentation;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LevelRenderer.class)
abstract class NativeContainerRendererMixin {
    @Inject(method = "submitBlockEntities", at = @At("HEAD"))
    private void moddedmc$nativeContainers(PoseStack poses, LevelRenderState state,
            SubmitNodeCollector nodes, CallbackInfo callback) {
        NativeContainerPresentation.extract(((LevelRenderer) (Object) this).blockEntityRenderDispatcher(), state);
    }
}
