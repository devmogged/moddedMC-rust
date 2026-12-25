package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.MapWaypoints;
import dev.moddedmc.companion.NativeMapCanvas;
import net.minecraft.client.renderer.MapRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.MapRenderState;
import net.minecraft.client.renderer.texture.TextureAtlas;
import net.minecraft.world.level.saveddata.maps.MapId;
import net.minecraft.world.level.saveddata.maps.MapItemSavedData;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MapRenderer.class)
abstract class NativeMapRendererMixin {

    @Shadow @Final private TextureAtlas decorationSprites;

    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$extractWaypoints(MapId id, MapItemSavedData data, MapRenderState state, CallbackInfo ci) {
        MapWaypoints.extract(state, decorationSprites);
    }

    @Inject(method = "render", at = @At("TAIL"))
    private void moddedmc$submitCanvasOverlays(MapRenderState state, PoseStack pose, SubmitNodeCollector collector,
                                               boolean frame, int light, CallbackInfo ci) {
        NativeMapCanvas.submit(state, pose, collector, frame, light);
        MapWaypoints.submit(state, pose, collector, light);
    }
}
