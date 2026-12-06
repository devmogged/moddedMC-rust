package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MusketPresentation;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.phys.Vec2;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Player.class)
abstract class ScopePlayerMixin {
    @Inject(method = "isScoping", at = @At("HEAD"), cancellable = true)
    private void moddedmc$scope(CallbackInfoReturnable<Boolean> cir) {
        if (MusketPresentation.scoped((Player)(Object)this)) cir.setReturnValue(true);
    }
}

@Mixin(AbstractClientPlayer.class)
abstract class ScopeFovMixin {
    @Inject(method = "getFieldOfViewModifier", at = @At("HEAD"), cancellable = true)
    private void moddedmc$scopeFov(boolean firstPerson, float effects, CallbackInfoReturnable<Float> cir) {
        if (firstPerson && (Object)this instanceof LocalPlayer player && MusketPresentation.scoped(player))
            cir.setReturnValue(MusketPresentation.fieldOfView());
    }
}

@Mixin(LocalPlayer.class)
abstract class ScopeMovementMixin {
    @Inject(method = "canStartSprinting", at = @At("HEAD"), cancellable = true)
    private void moddedmc$scopeSprint(CallbackInfoReturnable<Boolean> cir) {
        if (MusketPresentation.scoped((LocalPlayer)(Object)this)) cir.setReturnValue(false);
    }

    @Inject(method = "modifyInput", at = @At("RETURN"), cancellable = true)
    private void moddedmc$scopeMovement(Vec2 input, CallbackInfoReturnable<Vec2> cir) {
        var player = (LocalPlayer)(Object)this;
        if (MusketPresentation.scoped(player) && !player.isUsingItem())
            cir.setReturnValue(cir.getReturnValue().scale(0.2f));
    }
}
