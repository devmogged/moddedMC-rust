package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.DragonDebug;
import net.minecraft.client.renderer.debug.DebugRenderer;
import net.minecraft.client.renderer.culling.Frustum;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(DebugRenderer.class)
abstract class DragonDebugRendererMixin {
    @Inject(method="emitGizmos",at=@At("TAIL"))
    private void moddedmc$debug(Frustum frustum,double x,double y,double z,float partial,CallbackInfo ci) {
        DragonDebug.drawGizmos();
    }
}
