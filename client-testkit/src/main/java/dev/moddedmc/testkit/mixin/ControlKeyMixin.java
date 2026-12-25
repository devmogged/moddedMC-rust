package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.ControlKey;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Minecraft.class)
abstract class ControlKeyMixin {
    @Inject(method = "hasControlDown", at = @At("HEAD"), cancellable = true)
    private void testkit$control(CallbackInfoReturnable<Boolean> result) {
        if (ControlKey.down()) result.setReturnValue(true);
    }
}
