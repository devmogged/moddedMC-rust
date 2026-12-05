package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.testkit.DisplayMeshProbe;
import dev.moddedmc.testkit.Observations;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Pseudo
@Mixin(targets = "dev.moddedmc.companion.rig.DisplayMeshes$Frame", remap = false)
abstract class DisplayMeshObservationMixin implements DisplayMeshProbe.Installed {
    @Shadow public abstract Identifier model();
    @Shadow public abstract BlockPos pos();
    @Shadow public abstract UUID entity();
    @Shadow public abstract List<Map<String, Object>> submittedLayers();

    @Inject(method = "submit", at = @At("RETURN"))
    private void testkitSubmitted(PoseStack pose, SubmitNodeCollector collector,
                                  CameraRenderState camera, CallbackInfo ci) {
        if (Observations.ENABLED && DisplayMeshProbe.watching(pos(), model()))
            DisplayMeshProbe.submitted(entity(), submittedLayers());
    }
}
