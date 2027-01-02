package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MobModels;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.render.GuiRenderer;
import net.minecraft.client.gui.render.pip.GuiEntityRenderer;
import net.minecraft.client.renderer.feature.FeatureRenderDispatcher;
import net.minecraft.client.renderer.state.gui.GuiRenderState;
import net.minecraft.client.renderer.state.gui.pip.GuiEntityRenderState;
import net.minecraft.client.renderer.state.gui.pip.PictureInPictureRenderState;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.util.ArrayList;
import java.util.List;

@Mixin(GuiRenderer.class)
abstract class BookPortraitRendererMixin {
    @Shadow @Final private GuiRenderState renderState;
    @Shadow @Final private FeatureRenderDispatcher featureRenderDispatcher;

    // Vanilla defers GUI blits until every portrait has been prepared. Each
    // simultaneous preview therefore needs its own texture until the draw.
    @Unique private final List<GuiEntityRenderer> moddedmc$portraits = new ArrayList<>();
    @Unique private int moddedmc$used;

    @Inject(method = "preparePictureInPictureState", at = @At("HEAD"), cancellable = true)
    private void moddedmc$portrait(PictureInPictureRenderState state, int scale, CallbackInfo ci) {
        if (!(state instanceof GuiEntityRenderState entity)
                || !(entity.renderState() instanceof MobModels.BookState)) return;
        if (moddedmc$used == moddedmc$portraits.size()) {
            moddedmc$portraits.add(new GuiEntityRenderer(
                    Minecraft.getInstance().getEntityRenderDispatcher()));
        }
        moddedmc$portraits.get(moddedmc$used++)
                .prepare(entity, renderState, featureRenderDispatcher, scale);
        ci.cancel();
    }

    @Inject(method = "preparePictureInPicture", at = @At("RETURN"))
    private void moddedmc$releaseUnused(CallbackInfo ci) {
        while (moddedmc$portraits.size() > moddedmc$used) moddedmc$portraits.removeLast().close();
        moddedmc$used = 0;
    }

    @Inject(method = "close", at = @At("HEAD"))
    private void moddedmc$closePortraits(CallbackInfo ci) {
        moddedmc$portraits.forEach(GuiEntityRenderer::close);
        moddedmc$portraits.clear();
        moddedmc$used = 0;
    }
}
