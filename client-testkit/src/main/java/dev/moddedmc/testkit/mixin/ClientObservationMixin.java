package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import dev.moddedmc.testkit.EntityPresentationProbe;
import dev.moddedmc.testkit.DisplayMeshProbe;
import dev.moddedmc.testkit.PrivateMeshProbe;
import dev.moddedmc.testkit.WorldMeshProbe;
import dev.moddedmc.testkit.TimedBlockModelProbe;
import dev.moddedmc.testkit.PonderWireProbe;
import dev.moddedmc.testkit.SpatialProbes;
import dev.moddedmc.testkit.WorldTextProbe;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Minecraft.class)
abstract class ClientObservationMixin {
    @Inject(method = "tick", at = @At("HEAD"))
    private void testkitTick(CallbackInfo ci) { Observations.tick((Minecraft)(Object)this); }

    @Inject(method = "pick", at = @At("RETURN"))
    private void testkitPick(float partialTick, CallbackInfo ci) {
        if (Observations.ENABLED) SpatialProbes.recordPick((Minecraft)(Object)this, partialTick);
    }

    @Inject(method = "renderFrame", at = @At("RETURN"))
    private void testkitFrame(boolean renderLevel, CallbackInfo ci) {
        if (Observations.ENABLED) {
            Observations.frame(((Minecraft)(Object)this).getWindow().handle());
            EntityPresentationProbe.frameCompleted(renderLevel);
            DisplayMeshProbe.frameCompleted(renderLevel);
            PrivateMeshProbe.frameCompleted(renderLevel);
            WorldMeshProbe.frameCompleted(renderLevel);
            TimedBlockModelProbe.frameCompleted(renderLevel);
            PonderWireProbe.frameCompleted();
            WorldTextProbe.frameCompleted(renderLevel);
        }
    }
}
