package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BlockDisplayUse;
import dev.moddedmc.companion.BlockEntityPresentation;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.ExtendoGripTargeting;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.MusketPresentation;
import dev.moddedmc.companion.MultipartTargeting;
import dev.moddedmc.companion.SlidingDoorShapes;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyVariable;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Minecraft.class)
abstract class MountedInputMixin {
    @Unique private EntityHitResult moddedmc$extendedUseHit;

    @Inject(method = "pick", at = @At(value = "FIELD", opcode = Opcodes.PUTFIELD,
            target = "Lnet/minecraft/client/Minecraft;hitResult:Lnet/minecraft/world/phys/HitResult;",
            shift = At.Shift.AFTER))
    private void moddedmc$pickExtendedDoor(float partialTick, CallbackInfo ci) {
        SlidingDoorShapes.pick((Minecraft)(Object)this, partialTick);
    }

    @Inject(method = "startAttack", at = @At("HEAD"), cancellable = true)
    private void moddedmc$attack(CallbackInfoReturnable<Boolean> cir) {
        Minecraft client = (Minecraft) (Object) this;
        if (PlayerActions.suppressAttackPress(client) || PlayerActions.attackHeldItem(client)
                || MusketPresentation.fire(client) || MultipartTargeting.attack(client)) {
            cir.setReturnValue(false);
        } else {
            ExtendoGripTargeting.pickOnClick(client);
        }
    }

    @ModifyVariable(method = "continueAttack", at = @At("HEAD"), argsOnly = true)
    private boolean moddedmc$continueAttack(boolean attacking) {
        var client = (Minecraft)(Object)this;
        return attacking && !MusketPresentation.scoped(client.player) && !PlayerActions.suppressAttack(client);
    }

    @Inject(method = "startUseItem", at = @At("HEAD"), cancellable = true)
    private void moddedmc$use(CallbackInfo ci) {
        moddedmc$extendedUseHit = null;
        Minecraft client = (Minecraft) (Object) this;
        if (PlayerActions.suppressUse(client) || MusketPresentation.scoped(client.player)
                || PlayerActions.controlUseHeldItem(client)) {
            ci.cancel();
        } else {
            PlayerActions.preUseGesture(client, true);
        }
    }

    @Inject(method = "startUseItem", at = @At("RETURN"))
    private void moddedmc$endUse(CallbackInfo ci) {
        moddedmc$extendedUseHit = null;
        PlayerActions.preUseGesture((Minecraft) (Object) this, false);
    }

    @Inject(method = "startUseItem", at = @At(value = "FIELD", ordinal = 0,
            target = "Lnet/minecraft/client/Minecraft;hitResult:Lnet/minecraft/world/phys/HitResult;"),
            cancellable = true)
    private void moddedmc$useBlockDisplay(CallbackInfo ci) {
        Minecraft client = (Minecraft) (Object) this;
        if (BlockDisplayUse.use(client) || BlockEntityPresentation.useOffhandBrush(client)) {
            PlayerActions.preUseGesture(client, false);
            ci.cancel();
            return;
        }
        moddedmc$extendedUseHit = ExtendoGripTargeting.pickOnClick(client);
        // Vanilla skips both hands entirely on an empty-hand miss. Send one
        // ordinary predicted use packet only on servers advertising this hook.
        if (Companion.canUsePreUseRay() && client.player != null && client.gameMode != null
                && !client.player.isSpectator() && client.player.isAlive()
                && client.hitResult != null && client.hitResult.getType() == HitResult.Type.MISS
                && client.player.getMainHandItem().isEmpty() && client.player.getOffhandItem().isEmpty()) {
            client.gameMode.useItem(client.player, InteractionHand.MAIN_HAND);
            PlayerActions.preUseGesture(client, false);
            ci.cancel();
        }
    }

    // In 26.3 startUseItem applies its own vanilla range check after the
    // click ray and world-border test. Leave ordinary accepted uses intact.
    @Redirect(method = "startUseItem", at = @At(value = "INVOKE", ordinal = 0,
            target = "Lnet/minecraft/client/player/LocalPlayer;isWithinEntityInteractionRange(Lnet/minecraft/world/entity/Entity;D)Z"))
    private boolean moddedmc$useExtendedGripRange(LocalPlayer player, Entity target, double extra) {
        return player.isWithinEntityInteractionRange(target, extra)
                || ExtendoGripTargeting.acceptsUseRange((Minecraft) (Object) this, player, target,
                        moddedmc$extendedUseHit);
    }
}
