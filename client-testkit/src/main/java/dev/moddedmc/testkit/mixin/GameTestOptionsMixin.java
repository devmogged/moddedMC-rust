package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;

/** Fabric 6.0.12 sets anisotropy bit 0; Minecraft 26.3 permits 1–3. */
@Mixin(targets = "net.fabricmc.fabric.impl.client.gametest.context.ClientGameTestContextImpl", remap = false)
abstract class GameTestOptionsMixin {
    @ModifyArg(method = "initGameOptions", at = @At(value = "INVOKE",
        target = "Lnet/minecraft/client/OptionInstance;set(Ljava/lang/Object;)V", ordinal = 1),
        index = 0, remap = false)
    private static Object testkitValidAnisotropy(Object value) {
        return Observations.ENABLED && Integer.valueOf(0).equals(value) ? Integer.valueOf(1) : value;
    }
}
