package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BlockDisplayUse;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.MultipartTargeting;
import dev.moddedmc.companion.SlidingDoorShapes;
import net.minecraft.client.Minecraft;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyVariable;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Minecraft.class)
abstract class MountedInputMixin {
    @Inject(method = "pick", at = @At(value = "FIELD", opcode = Opcodes.PUTFIELD,
            target = "Lnet/minecraft/client/Minecraft;hitResult:Lnet/minecraft/world/phys/HitResult;",
            shift = At.Shift.AFTER))
    private void moddedmc$pickExtendedDoor(float partialTick, CallbackInfo ci) {
        SlidingDoorShapes.pick((Minecraft)(Object)this, partialTick);
    }

    @Inject(method = "startAttack", at = @At("HEAD"), cancellable = true)
    private void moddedmc$attack(CallbackInfoReturnable<Boolean> cir) {
        Minecraft client = (Minecraft) (Object) this;
        if (PlayerActions.suppressAttack(client) || MultipartTargeting.attack(client)) cir.setReturnValue(false);
    }

    @ModifyVariable(method = "continueAttack", at = @At("HEAD"), argsOnly = true)
    private boolean moddedmc$continueAttack(boolean attacking) {
        return attacking && !PlayerActions.suppressAttack((Minecraft) (Object) this);
    }

    @Inject(method = "startUseItem", at = @At("HEAD"), cancellable = true)
    private void moddedmc$use(CallbackInfo ci) {
        if (PlayerActions.suppressUse((Minecraft) (Object) this)) ci.cancel();
    }

    @Inject(method = "startUseItem", at = @At(value = "FIELD", ordinal = 0,
            target = "Lnet/minecraft/client/Minecraft;hitResult:Lnet/minecraft/world/phys/HitResult;"),
            cancellable = true)
    private void moddedmc$useBlockDisplay(CallbackInfo ci) {
        if (BlockDisplayUse.use((Minecraft) (Object) this)) ci.cancel();
    }
}
