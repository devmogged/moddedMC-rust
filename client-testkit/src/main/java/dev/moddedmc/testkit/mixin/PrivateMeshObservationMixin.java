package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.testkit.Observations;
import dev.moddedmc.testkit.PrivateMeshProbe;
import java.util.Map;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Pseudo
@Mixin(targets = "dev.moddedmc.companion.PrivateMeshes$Frame", remap = false)
abstract class PrivateMeshObservationMixin implements PrivateMeshProbe.Installed {
    @Shadow public abstract Identifier key();
    @Shadow public abstract Map<String, Object> submitted();

    @Inject(method = "submit", at = @At("RETURN"))
    private void testkitSubmitted(PoseStack pose, SubmitNodeCollector collector,
                                  CameraRenderState camera, CallbackInfo ci) {
        if (Observations.ENABLED && PrivateMeshProbe.watching(key()))
            PrivateMeshProbe.submitted(submitted());
    }
}
