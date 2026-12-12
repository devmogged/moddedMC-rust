package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.MobModels;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientLevel.class)
abstract class MobAmbientTickMixin {
    @Inject(method = "tickNonPassenger", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/entity/Entity;tick()V", shift = At.Shift.AFTER))
    private void moddedmc$ambient(Entity entity, CallbackInfo ci) {
        MobModels.emitAmbient(entity);
    }

    @Inject(method = "tickPassenger", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/entity/Entity;rideTick()V", shift = At.Shift.AFTER))
    private void moddedmc$passengerAmbient(Entity vehicle, Entity passenger, CallbackInfo ci) {
        MobModels.emitAmbient(passenger);
    }
}
