package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ponder.PonderIndex;
import net.minecraft.client.gui.render.pip.PictureInPictureRenderer;
import net.minecraft.client.renderer.GameRenderer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;

import java.util.List;

/** Registers the Ponder scene renderer next to vanilla's picture-in-picture renderers. */
@Mixin(GameRenderer.class)
abstract class PonderRendererMixin {
    @ModifyArg(method = "<init>", index = 2, at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/gui/render/GuiRenderer;<init>(Lnet/minecraft/client/renderer/state/gui/GuiRenderState;Lnet/minecraft/client/renderer/feature/FeatureRenderDispatcher;Ljava/util/List;)V"))
    private List<PictureInPictureRenderer<?>> moddedmc$addPonder(List<PictureInPictureRenderer<?>> renderers) {
        return PonderIndex.renderers(renderers);
    }
}
